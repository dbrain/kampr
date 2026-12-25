package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.NodeInfo

fun approvalWhat(approval: Approval): String = when (approval.action) {
    "start" -> "Run"
    "input" -> "Type into a pane"
    "manage" -> "Change the herd"
    "read" -> "Read files"
    "write" -> "Write files"
    else -> approval.action.replaceFirstChar(Char::uppercase)
}

private fun place(node: String, cwd: String?, nodes: List<NodeInfo>) = listOfNotNull(nodes.firstOrNull { it.id == node }?.name ?: node, cwd).joinToString(" · ")

fun approvalWhere(approval: Approval, nodes: List<NodeInfo>): String = place(approval.node, approval.cwd, nodes)

private fun approvalLine(approval: Approval, nodes: List<NodeInfo>): String {
    val also = approval.also?.let { ", and ${it.action} ${place(it.node, it.cwd, nodes)}" }.orEmpty()
    return "${approvalWhat(approval)} · ${approvalWhere(approval, nodes)}$also"
}

private fun always(approval: Approval, nodes: List<NodeInfo>): String {
    val where = approvalWhere(approval, nodes)
    val what = when (approval.action) {
        "start" -> "to run in $where"

        "read", "write" -> listOfNotNull(
            "to ${approval.action} $where",
            approval.also?.let { "${it.action} ${place(it.node, it.cwd, nodes)}" },
        ).joinToString(" and ")

        else -> "this on ${where.substringBefore(" · ")}"
    }
    return "Always allow ${approval.grant} $what"
}

// An agent's ask: there is no pane to open, only an answer to give, so the answer is the row.
@Composable
fun ApprovalNotice(approval: Approval, nodes: List<NodeInfo>, onDecide: (Decision) -> Unit) {
    val tokens = Kampr.tokens
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(7.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            Mark(tokens.color.blocked, MarkShape.Bar, 8.dp)
            KText("${approval.asker} asks", tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f))
        }
        KText(approval.summary.ifBlank { approvalWhat(approval) }, tokens.type.body, tokens.color.text, maxLines = 3, overflow = ELIDE_MIDDLE)
        KText(approvalLine(approval, nodes), tokens.type.captionSmall, tokens.color.mute, maxLines = 3)
        DecisionRow(approval, nodes, onDecide)
    }
}

@Composable
fun DecisionRow(approval: Approval, nodes: List<NodeInfo>, onDecide: (Decision) -> Unit) {
    val tokens = Kampr.tokens
    val ask = "${approval.asker}: ${approval.summary}"
    Joined(Modifier.fillMaxWidth()) {
        PrimaryAction("Allow", { onDecide(Decision.Allow) }, Modifier.weight(1f), tokens.type.buttonSmall, 10.dp, label = "Allow $ask")
        QuietAction(
            "Always",
            { onDecide(Decision.Always) },
            Modifier.weight(1f),
            label = always(approval, nodes),
        )
        QuietAction("Deny", { onDecide(Decision.Deny) }, Modifier.weight(1f), label = "Deny $ask")
    }
}
