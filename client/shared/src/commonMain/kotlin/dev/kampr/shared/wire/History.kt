package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.longOrNull

@Serializable
data class HistoryExit(val code: Int? = null, val signal: Int? = null)

// docs/30: a Kampr session that ended, as `history.list` lists it. `id` is the global pane id it
// had while live, which the node still serves `watch` and `find` on, read-only.
@Immutable
@Serializable
data class HistoryEntry(
    val id: String,
    @SerialName("node_id") val nodeId: String,
    val session: String = "",
    val kind: String = "native",
    val label: String? = null,
    val command: String? = null,
    val cwd: String? = null,
    val cohort: String? = null,
    val grant: String? = null,
    val tags: List<String> = emptyList(),
    @SerialName("started_unix") val startedUnix: Long? = null,
    @SerialName("ended_unix") val endedUnix: Long = 0,
    val exit: HistoryExit = HistoryExit(),
    val bytes: Long = 0,
    // The session label of the agent socket that started a run, so it is listed with that agent.
    @SerialName("agent_label") val agentLabel: String? = null,
)

// One hit of `history.search`, `search.convos` or `search.files` (docs/30 §3, §5). `pane` is global,
// and empty for a file; `ended` says it has left the herd.
@Immutable
data class SearchHit(
    val pane: String,
    val line: String,
    val ended: Boolean = false,
    val title: String? = null,
    val turn: String? = null,
    val role: String? = null,
    val agent: String? = null,
    val cwd: String? = null,
    val path: String? = null,
    val row: Int? = null,
    val at: Long? = null,
)

// `ended` is read as any present, non-false value, so an `ended_unix`-shaped answer still reads
// as ended rather than dropping the hit.
internal fun searchHits(element: JsonElement?): List<SearchHit> = (element as? JsonArray).orEmpty().mapNotNull { item ->
    val hit = item as? JsonObject ?: return@mapNotNull null
    fun text(key: String) = (hit[key] as? JsonPrimitive)?.contentOrNull
    fun number(key: String) = (hit[key] as? JsonPrimitive)?.longOrNull
    val ended = hit["ended"] as? JsonPrimitive
    val path = text("path")
    SearchHit(
        pane = text("pane") ?: if (path != null) "" else return@mapNotNull null,
        line = text("line").orEmpty(),
        ended = ended != null && (ended.booleanOrNull ?: (ended.longOrNull != null)),
        title = text("title"),
        turn = text("turn"),
        role = text("role"),
        agent = text("agent"),
        cwd = text("cwd"),
        path = path,
        row = number("row")?.toInt(),
        at = number("at"),
    )
}
