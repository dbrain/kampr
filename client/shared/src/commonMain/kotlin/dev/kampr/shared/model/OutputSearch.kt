package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.OutputHit
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val ASK = "history.search:"

// The client's own half of docs/30 §3, kept per device under Appearance → Search.
data class SearchPrefs(val output: Boolean = true, val pauseMs: Int = 300, val minChars: Int = 3)

data class OutputAnswer(val node: String, val hits: List<OutputHit>, val total: Int, val stopped: String?)

// Ctrl+K's "In output": `history.search` to every machine that offers it, once typing has paused.
// Each ask carries its round in the `rid`, so an answer to a query that has since been replaced is
// dropped rather than shown under the new one.
@Stable
class OutputSearch(private val scope: CoroutineScope, private val send: (ClientMsg) -> Unit) {
    var query: String? by mutableStateOf(null)
        private set

    var answers: List<OutputAnswer> by mutableStateOf(emptyList())
        private set

    var waiting: Set<String> by mutableStateOf(emptySet())
        private set

    private var round = 0
    private var pending: Job? = null

    fun type(text: String, nodes: List<NodeInfo>, prefs: SearchPrefs) {
        clear()
        val wanted = text.trim()
        if (!prefs.output || wanted.length < prefs.minChars) return
        val targets = nodes.filter { ManageOp.HistorySearch.OP in it.ops && it.isReachable }.map { it.id }
        if (targets.isEmpty()) return
        val mine = round
        pending = scope.launch {
            delay(prefs.pauseMs.toLong())
            query = wanted
            waiting = targets.toSet()
            for (node in targets) send(ClientMsg.Manage(ManageOp.HistorySearch(node, wanted), "$ASK$mine:$node"))
        }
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
        if (ack.op != ManageOp.HistorySearch.OP) return
        val rid = ack.rid?.takeIf { it.startsWith(ASK) }?.removePrefix(ASK) ?: return
        val node = rid.substringAfter(':')
        if (rid.substringBefore(':').toIntOrNull() != round || node !in waiting) return
        waiting = waiting - node
        val hits = ack.hits.orEmpty().takeIf { ack.ok }.orEmpty()
        answers = answers + OutputAnswer(node, hits, ack.total ?: hits.size, if (ack.ok) ack.stopped else "refused")
    }
}
