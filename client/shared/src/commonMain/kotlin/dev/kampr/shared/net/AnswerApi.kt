package dev.kampr.shared.net

import dev.kampr.shared.push.KIND_RULE
import dev.kampr.shared.push.Notice
import io.ktor.client.HttpClient
import io.ktor.client.request.post
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.contentType
import io.ktor.http.isSuccess
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

// Answers the question a notification was about (docs/16), by its id: one the node has moved on
// from is refused, never given to whatever is asked now.
class AnswerApi(private val client: HttpClient, private val endpoint: Endpoint) {
    // Why it was not answered, or null once it was.
    suspend fun answer(notice: Notice, key: String, text: String? = null): String? {
        val (path, body) = asked(notice, key, text) ?: return "This notification has nothing to answer."
        return try {
            val response = client.post("${endpoint.httpBase}$path") {
                authorized(endpoint)
                contentType(ContentType.Application.Json)
                setBody(body.toString())
            }
            if (response.status.isSuccess()) null else reason(response.bodyAsText()) ?: "The node refused it (${response.status.value})."
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            "The node could not be reached."
        }
    }

    // A rule's press is never an answer to a question or an approval, whatever else its notice carries.
    private fun asked(notice: Notice, key: String, text: String?): Pair<String, JsonObject>? {
        val act = notice.act
        val id = notice.answer?.id
        val pane = notice.pane
        return when {
            act != null -> "/api/act" to buildJsonObject {
                put("id", act.id)
                put("key", key)
            }

            notice.kind == KIND_RULE || id == null -> null

            pane == null -> "/api/approve" to buildJsonObject {
                put("id", id)
                put("decision", key)
            }

            else -> "/api/answer" to buildJsonObject {
                put("pane", pane)
                put("id", id)
                put("key", key)
                text?.let { put("text", it) }
            }
        }
    }

    private fun reason(body: String): String? = runCatching {
        Json.parseToJsonElement(body).jsonObject["error"]?.jsonPrimitive?.content
    }.getOrNull()
}
