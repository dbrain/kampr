package dev.kampr.shared.net

import io.ktor.client.HttpClient
import io.ktor.client.request.get
import io.ktor.client.request.post
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.HttpStatusCode
import io.ktor.http.contentType
import io.ktor.http.isSuccess
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

// Composed, not fetched: no route serves this shape, and inventing one would have been a second
// spelling of `/api/node` and `/api/devices`. `address` is the node's own canonical origin — the
// URL a second device is pointed at, which the socket never carries.
data class SetupStatus(
    val address: String,
    val devices: Int = 0,
    val version: String? = null,
    // The same two answers `hello.security` gives, from the route that needs no token — which is
    // the only way a device with no token yet can be offered the passkey that would get it one.
    val passkeys: Boolean = false,
    val installable: Boolean = false,
)

// The node's `Device`, field for field. `created_at`/`last_seen_at` are epoch seconds, not
// strings — the shape this decoded into before named two columns that have never been sent.
@Serializable
data class DeviceRecord(
    val id: String,
    val name: String,
    val role: String = "readonly",
    @SerialName("created_at") val createdAt: Long? = null,
    @SerialName("last_seen_at") val lastSeenAt: Long? = null,
    @SerialName("expires_at") val expiresAt: Long? = null,
    @SerialName("revoked_at") val revokedAt: Long? = null,
    @SerialName("user_agent") val userAgent: String? = null,
    val origin: String? = null,
    // Whether this row still opens the door, decided by the node: it returns revoked and expired
    // rows alike, and expiry is its clock to judge rather than a phone's. Additive, so a node that
    // has never sent it leaves this client reading exactly what it could read before — that the
    // row was not revoked.
    @SerialName("active") private val activeFlag: Boolean? = null,
) {
    val active: Boolean get() = activeFlag ?: (revokedAt == null)

    val expired: Boolean get() = !active && revokedAt == null
}

// `/auth/pair` answers with the device it just enrolled, and that id is the only way a client can
// tell itself apart from the others in the list — a device that cannot recognise itself offers
// "Revoke" against the connection it is using.
data class Enrolment(val token: String, val deviceId: String?, val name: String?, val role: String?)

// What a redemption settled as. `Busy` and `Unreachable` are worth another press with the code
// already typed; `Refused` never is.
sealed interface Pairing {
    data class Enrolled(val enrolment: Enrolment) : Pairing
    data object Refused : Pairing
    data object Busy : Pairing
    data object Unreachable : Pairing
}

@Serializable
private data class DeviceList(val devices: List<DeviceRecord> = emptyList())

@Serializable
private data class PairResult(val token: String? = null, val device: DeviceRecord? = null)

@Serializable
private data class PairingOffer(val code: String, val role: String = "full", @SerialName("expires_in") val expiresIn: Long = 0)

@Serializable
private data class RedeemRequest(val code: String, @SerialName("device_name") val deviceName: String? = null)

// Every route here is one the node actually serves. It used to call `/auth/status`,
// `/auth/devices` and `/auth/devices/{id}/revoke` — two of which the SPA fallback answered with
// 200 and a page of HTML, and the third with 405, all of it swallowed by `getOrNull`.
class AuthApi(
    private val client: HttpClient,
    private val endpoint: Endpoint,
    private val node: NodeApi = NodeApi(client, endpoint),
) {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
        encodeDefaults = true
    }

    suspend fun status(): SetupStatus? {
        val info = node.info() ?: return null
        return SetupStatus(
            address = info.security.origin.ifBlank { endpoint.httpBase },
            devices = devices().count { it.active },
            version = info.build,
            passkeys = info.security.passkeys,
            installable = info.security.installable,
        )
    }

    suspend fun devices(): List<DeviceRecord> = get("/api/devices") { json.decodeFromString(DeviceList.serializer(), it).devices } ?: emptyList()

    // Ktor does not throw on a non-2xx, so without this a revocation the node refused — or never
    // routed — reports success and the device stays in the list, still connected.
    suspend fun revoke(id: String): Boolean = runCatching {
        client.post("${endpoint.httpBase}/api/devices/$id/revoke") { authorized(endpoint) }.status.isSuccess()
    }.getOrDefault(false)

    suspend fun renew(id: String): Boolean = runCatching {
        client.post("${endpoint.httpBase}/api/devices/$id/renew") { authorized(endpoint) }.status.isSuccess()
    }.getOrDefault(false)

    suspend fun logout(): Boolean = runCatching {
        client.post("${endpoint.httpBase}/auth/logout") { authorized(endpoint) }.status.isSuccess()
    }.getOrDefault(false)

    // A code minted by an already-enrolled device is armed by construction, so the browser wizard
    // can print one that redeems as it stands. A code printed at a console cannot: `kampr setup`
    // is a herdr popup and a read-only device sees every frame of it.
    suspend fun pairingCode(): String? = runCatching {
        val response = client.post("${endpoint.httpBase}/api/pair") { authorized(endpoint) }
        if (!response.status.isSuccess()) {
            null
        } else {
            json.decodeFromString(PairingOffer.serializer(), response.bodyAsText()).code
        }
    }.getOrNull()

    // A refused code is a refusal, not a token. Treating the typed code as a bearer is what turned
    // a mistyped pairing code into an endless `auth.rejected` loop with nothing on screen — and a
    // node that answered `503` because it was busy is not a refusal at all, so collapsing the two
    // sent an operator hunting for a typo in a code that was correct.
    suspend fun pair(code: String, deviceName: String? = null): Pairing = runCatching {
        val response = client.post("${endpoint.httpBase}/auth/pair") {
            gated(endpoint)
            contentType(ContentType.Application.Json)
            setBody(json.encodeToString(RedeemRequest.serializer(), RedeemRequest(code, deviceName)))
        }
        when {
            response.status == HttpStatusCode.ServiceUnavailable -> Pairing.Busy

            !response.status.isSuccess() -> Pairing.Refused

            else -> {
                val result = json.decodeFromString(PairResult.serializer(), response.bodyAsText())
                result.token
                    ?.let { Pairing.Enrolled(Enrolment(it, result.device?.id, result.device?.name, result.device?.role)) }
                    ?: Pairing.Refused
            }
        }
    }.getOrDefault(Pairing.Unreachable)

    private suspend fun <T> get(path: String, parse: (String) -> T): T? = runCatching {
        val response = client.get("${endpoint.httpBase}$path") { authorized(endpoint) }
        if (response.status.isSuccess()) parse(response.bodyAsText()) else null
    }.getOrNull()
}
