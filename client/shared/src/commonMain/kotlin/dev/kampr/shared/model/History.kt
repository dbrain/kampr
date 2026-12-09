package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg

private const val LIST = "history.list:"
private const val NAMED = "history.ids:"

// docs/30's archive, as much of it as `is:ended` has asked for. Held by the app, not the list, so
// an answer that lands while nothing is drawn is there when it is. An ack names no node, so each
// ask carries its machine in the `rid`.
//
// A machine is asked once while `is:ended` is in force, and again when one of its Kampr sessions
// has left the herd since, because that session is now in its archive.
@Stable
class HistoryBook(
    private val send: (ClientMsg) -> Unit,
    private val kept: (List<PaneInfo>) -> Unit,
) {
    private var held by mutableStateOf<Map<String, List<PaneInfo>>>(emptyMap())

    private val asked = HashMap<String, Set<String>>()

    // Newest first across every machine: the stamps share one format, so their order is the time's.
    val ended: List<PaneInfo> get() = held.values.flatten().sortedByDescending { it.updatedAt }

    fun want(nodes: List<NodeInfo>, panes: List<PaneInfo>) {
        val offering = nodes.filter { ManageOp.HistoryList.OP in it.ops && it.isReachable }.mapTo(HashSet()) { it.id }
        asked.keys.retainAll(offering)
        for (node in offering) {
            val live = panes.filter { it.nodeId == node && (it.isNative || it.fleet != null) }.mapTo(HashSet()) { it.id }
            val before = asked.put(node, live)
            if (before == null || !live.containsAll(before)) send(ClientMsg.Manage(ManageOp.HistoryList(node), LIST + node))
        }
    }

    // One session by id, for a pane opened from somewhere other than this list: a search hit.
    fun fetch(paneId: String) {
        val node = paneId.substringBefore('/')
        send(ClientMsg.Manage(ManageOp.HistoryList(node, ids = listOf(paneId)), NAMED + node))
    }

    // Forgets what was asked, so the next `is:ended` or the next socket asks afresh.
    fun stop() = asked.clear()

    fun acked(ack: ServerMsg.Managed) {
        val rid = ack.rid ?: return
        if (ack.op != ManageOp.HistoryList.OP || !ack.ok) return
        val panes = ack.history.orEmpty().map { it.asPane() }
        when {
            rid.startsWith(LIST) -> held = held + (rid.removePrefix(LIST) to panes)
            !rid.startsWith(NAMED) -> return
        }
        kept(panes)
    }
}
