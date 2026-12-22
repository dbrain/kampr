package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ResumeRecord
import dev.kampr.shared.wire.ServerMsg

private const val ASK = "resume-ask:"
private const val RUN = "resume-run:"
private const val EACH = "resume-each:"
private const val DROP = "resume-drop:"

// docs/25's Resume after reboot. Held by the app, not the herd list, so an answer that lands while
// the list is not drawn is still there when it is. An ack names no node, so each ask carries its
// machine in the `rid`.
//
// Asked once per machine per socket and again when its mark moves, rather than per herd frame, which
// arrive with every status. A machine that drops out of the herd and comes back is asked again.
@Stable
class ResumeOffers(
    private val send: (ClientMsg) -> Unit,
    private val opened: (String?) -> Unit,
    private val refused: (ServerMsg.Managed) -> Unit,
) {
    private var offered by mutableStateOf<Map<String, List<ResumeRecord>>>(emptyMap())

    private val asked = HashMap<String, Long?>()

    // Each record spent here and its machine, so that an answer from before the machine got to it does
    // not offer it again.
    private val spent = HashMap<String, String>()

    fun on(node: String): List<ResumeRecord> = offered[node].orEmpty()

    fun herd(nodes: List<NodeInfo>) {
        val keeping = nodes.filter { it.resume == true && it.isReachable }.associate { it.id to it.resumes }
        asked.keys.retainAll(keeping.keys)
        offered = offered.filterKeys { it in keeping }
        for ((node, mark) in keeping) {
            if (node in asked && asked[node] == mark) continue
            asked[node] = mark
            ask(node)
        }
    }

    private fun ask(node: String) = send(ClientMsg.Manage(ManageOp.NativeResumable(node), ASK + node))

    fun disconnected() {
        asked.clear()
        spent.clear()
        offered = emptyMap()
    }

    fun resume(node: String, record: ResumeRecord) = run(node, record, RUN)

    // None is opened: there is no one of them to land on.
    fun resumeAll(node: String) = on(node).forEach { run(node, it, EACH) }

    private fun run(node: String, record: ResumeRecord, how: String) {
        spend(node, record)
        send(ClientMsg.Manage(ManageOp.NativeResume(node, record.id), how + record.id))
    }

    fun dismiss(node: String, record: ResumeRecord) {
        spend(node, record)
        send(ClientMsg.Manage(ManageOp.NativeResumeDismiss(node, record.id), DROP + record.id))
    }

    private fun spend(node: String, record: ResumeRecord) {
        spent[record.id] = node
        offered = offered + (node to on(node).filterNot { it.id == record.id })
    }

    fun acked(ack: ServerMsg.Managed) {
        val rid = ack.rid ?: return
        when {
            rid.startsWith(ASK) -> {
                val node = rid.removePrefix(ASK)
                if (node in asked) {
                    offered = offered + (node to ack.resumeRecords.orEmpty().filter { ack.ok && it.id !in spent })
                }
            }

            rid.startsWith(RUN) -> if (ack.ok) opened(ack.id) else refuse(ack, rid.removePrefix(RUN))

            rid.startsWith(EACH) -> if (!ack.ok) refuse(ack, rid.removePrefix(EACH))

            rid.startsWith(DROP) -> if (!ack.ok) refuse(ack, rid.removePrefix(DROP))
        }
    }

    // A shell that did not start is still there to resume.
    private fun refuse(ack: ServerMsg.Managed, record: String) {
        refused(ack)
        spent.remove(record)?.takeIf { it in asked }?.let(::ask)
    }
}
