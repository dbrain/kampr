package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.SearchHit
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.random.Random

private const val ASK = "search:"

// How long a machine still reading its conversations is left before it is asked again.
private const val AGAIN_MS = 2000L

// The client's own half of docs/30 §3 and §5, kept per device under Appearance → Search.
data class SearchPrefs(val output: Boolean = true, val pauseMs: Int = 300, val minChars: Int = 3, val everywhere: Boolean = false)

// In the order they are listed.
enum class SearchKind(val op: String, val title: String) {
    Convos("search.convos", "In conversations"),
    Files("search.files", "In files"),
    Output("history.search", "In output"),
}

data class SearchPlace(val kind: SearchKind, val node: String)

data class SearchAnswer(val place: SearchPlace, val hits: List<SearchHit>, val total: Int, val stopped: String?, val unread: Int)

// Ctrl+K past the names: each kind of search to every machine that offers it, once typing has
// paused. Each ask carries its round in the `rid`, so an answer to a query that has since been
// replaced is dropped rather than shown under the new one.
@Stable
class HerdSearch(private val scope: CoroutineScope, private val send: (ClientMsg) -> Unit) {
    var query: String? by mutableStateOf(null)
        private set

    var answers: List<SearchAnswer> by mutableStateOf(emptyList())
        private set

    var waiting: Set<SearchPlace> by mutableStateOf(emptySet())
        private set

    // This box to a node, among everybody else's behind the same hub: a newer search from it stops
    // the one before.
    private val box = Random.nextLong(Long.MAX_VALUE).toString(36)
    private var round = 0
    private var pending: Job? = null

    fun type(text: String, nodes: List<NodeInfo>, prefs: SearchPrefs, everywhere: Boolean, files: Boolean) {
        clear()
        val wanted = text.trim()
        if (wanted.length < prefs.minChars) return
        val kinds = SearchKind.entries.filter {
            when (it) {
                SearchKind.Convos -> everywhere
                SearchKind.Files -> everywhere && files
                SearchKind.Output -> everywhere || prefs.output
            }
        }
        val places = kinds.flatMap { kind -> nodes.filter { kind.op in it.ops && it.isReachable }.map { SearchPlace(kind, it.id) } }
        if (places.isEmpty()) return
        pending = scope.launch {
            delay(prefs.pauseMs.toLong())
            query = wanted
            places.forEach { ask(it, wanted) }
        }
    }

    private fun ask(place: SearchPlace, wanted: String) {
        waiting = waiting + place
        send(ClientMsg.Manage(ManageOp.Search(place.kind.op, place.node, wanted, box), "$ASK$round:${place.kind.name}:${place.node}"))
    }

    fun clear() {
        round++
        pending?.cancel()
        pending = null
        query = null
        answers = emptyList()
        waiting = emptySet()
    }

    fun acked(ack: ServerMsg.Managed) {
        val (asked, kind, node) = ack.rid?.takeIf { it.startsWith(ASK) }?.removePrefix(ASK)?.split(':', limit = 3)?.takeIf { it.size == 3 } ?: return
        val place = waiting.firstOrNull { it.kind.name == kind && it.node == node } ?: return
        if (asked.toIntOrNull() != round) return
        waiting = waiting - place
        val hits = ack.hits.orEmpty().takeIf { ack.ok }.orEmpty()
        val unread = ack.unread ?: 0
        val stopped = if (ack.ok) ack.stopped?.takeUnless { unread > 0 } else "refused"
        answers = answers.filterNot { it.place == place } + SearchAnswer(place, hits, ack.total ?: hits.size, stopped, unread)
        val wanted = query ?: return
        if (unread > 0) {
            val mine = round
            scope.launch {
                delay(AGAIN_MS)
                if (round == mine) ask(place, wanted)
            }
        }
    }
}
