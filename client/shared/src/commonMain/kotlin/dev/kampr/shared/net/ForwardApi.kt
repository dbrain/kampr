package dev.kampr.shared.net

import dev.kampr.shared.model.ForwardTarget
import io.ktor.client.HttpClient
import io.ktor.client.request.post
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.contentType
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

sealed interface Forwarded {
    data class Opened(val url: String) : Forwarded
    data class Refused(val reason: String) : Forwarded
}

@Serializable
private class ForwardBody(val node: String, val port: Int, val path: String)

@Serializable
private class ForwardAnswer(val url: String = "")

private val json = Json {
    ignoreUnknownKeys = true
    isLenient = true
}

// docs/31 §3: the URL carries a one-shot ticket, so it is opened straight away and never kept.
class ForwardApi(private val client: HttpClient, private val endpoint: Endpoint) {
    suspend fun open(target: ForwardTarget): Forwarded {
        val port = target.port
        val response = try {
            client.post("${endpoint.httpBase}/api/forward") {
                authorized(endpoint)
                contentType(ContentType.Application.Json)
                setBody(json.encodeToString(ForwardBody.serializer(), ForwardBody(target.nodeId, port, target.path)))
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Throwable) {
            return Forwarded.Refused("Could not reach the node: ${failure.message ?: "the request went nowhere"}.")
        }
        return when (val status = response.status.value) {
            200 -> runCatching { json.decodeFromString(ForwardAnswer.serializer(), response.bodyAsText()).url }.getOrDefault("")
                .takeIf { it.isNotBlank() }
                ?.let(Forwarded::Opened)
                ?: Forwarded.Refused("The node answered with no address for port $port.")

            403 -> Forwarded.Refused("This device is read-only, so it cannot open port $port.")

            404 -> Forwarded.Refused("The node does not know that machine any more.")

            409 -> Forwarded.Refused("Forwarding is not set up on this node.")

            else -> Forwarded.Refused("Could not open port $port: the node answered $status.")
        }
    }
}
