package dev.kampr.shared.net

import io.ktor.client.HttpClient
import io.ktor.client.request.delete
import io.ktor.client.request.get
import io.ktor.client.request.put
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.contentType
import io.ktor.http.encodeURLPathPart
import io.ktor.http.encodeURLQueryComponent
import io.ktor.http.isSuccess
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

// How far an agent device may go without a person saying yes (docs/28), in the words a person
// reads. `wire` is the node's.
enum class GrantMode(val wire: String, val title: String, val line: String) {
    AskNew("ask_new", "Ask for new places", "Asks the first time it runs in a folder on a machine, then remembers."),
    AskEach("ask_each", "Ask every time", "Asks for every run, every keystroke into a pane it did not start, and every other change."),
    Yolo("yolo", "Allow everything", "Allowed without asking. Still recorded, and revocable from here."),
    ReadOnly("read_only", "Look only", "Reads the herd. Every change is refused, its own runs included."),
    ;

    companion object {
        fun of(wire: String): GrantMode? = entries.firstOrNull { it.wire == wire }
    }
}

@Serializable
data class GrantRule(
    val id: String,
    val action: String,
    val node: String? = null,
    val cwd: String? = null,
    @SerialName("expires_at") val expiresAt: Long? = null,
    @SerialName("created_at") val createdAt: Long? = null,
)

@Serializable
data class AgentGrant(val device: DeviceRecord, val mode: String, val rules: List<GrantRule> = emptyList())

@Serializable
data class AuditEntry(
    val at: String,
    val action: String,
    val device: String? = null,
    @SerialName("device_name") val deviceName: String? = null,
    val role: String? = null,
    val peer: String? = null,
    val pane: String? = null,
    val detail: String? = null,
)

@Serializable
private data class GrantList(val grants: List<AgentGrant> = emptyList())

@Serializable
private data class AuditList(val entries: List<AuditEntry> = emptyList())

@Serializable
private data class ModeBody(val mode: String)

// Full devices only, like `/api/devices`. A null is a refusal or an unreachable node, never an
// empty answer: an operator told "no grants" about a node that refused to say is told a lie.
class AgentsApi(private val client: HttpClient, private val endpoint: Endpoint) {
    private val json = Json { ignoreUnknownKeys = true }

    suspend fun grants(): List<AgentGrant>? = get("/api/grants") { json.decodeFromString(GrantList.serializer(), it).grants }

    suspend fun audit(device: String, limit: Int = AUDIT_LINES): List<AuditEntry>? = get("/api/audit?device=${device.encodeURLQueryComponent()}&limit=$limit") { json.decodeFromString(AuditList.serializer(), it).entries }

    suspend fun setMode(device: String, mode: GrantMode): Boolean = runCatching {
        client.put("${endpoint.httpBase}/api/grants/${device.encodeURLPathPart()}/mode") {
            authorized(endpoint)
            contentType(ContentType.Application.Json)
            setBody(json.encodeToString(ModeBody.serializer(), ModeBody(mode.wire)))
        }.status.isSuccess()
    }.getOrDefault(false)

    suspend fun removeRule(device: String, rule: String): Boolean = runCatching {
        client.delete("${endpoint.httpBase}/api/grants/${device.encodeURLPathPart()}/rules/${rule.encodeURLPathPart()}") { authorized(endpoint) }.status.isSuccess()
    }.getOrDefault(false)

    private suspend fun <T> get(path: String, parse: (String) -> T): T? = runCatching {
        val response = client.get("${endpoint.httpBase}$path") { authorized(endpoint) }
        if (response.status.isSuccess()) parse(response.bodyAsText()) else null
    }.getOrNull()
}

const val AUDIT_LINES = 50
