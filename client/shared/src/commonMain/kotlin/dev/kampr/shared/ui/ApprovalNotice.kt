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

// An agent's ask, beside the blocked panes but not one of them: there is no pane to open, only an
// answer to give, so the answer is the card.
@Composable
fun ApprovalNotice(approval: Approval, nodes: List<NodeInfo>, compact: Boolean, onDecide: (Decision) -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(if (compact) tokens.radii.md else tokens.radii.lg)
    Column(
        Modifier
            .fillMaxWidth()
            .background(tokens.color.blockedBg, shape)
            .border(1.dp, tokens.color.blocked, shape)
            .padding(horizontal = if (compact) 13.dp else 16.dp, vertical = if (compact) 11.dp else 14.dp),
        verticalArrangement = Arrangement.spacedBy(if (compact) 6.dp else 9.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!compact) Mark(tokens.color.blocked, MarkShape.Square, 8.dp)
            LabelText(
                "${approval.asker} asks",
                tokens.type.caption.copy(fontWeight = tokens.label.weight, letterSpacing = tokens.label.tracking),
                tokens.color.blocked,
            )
        }
        KText(approval.summary.ifBlank { approvalWhat(approval) }, if (compact) tokens.type.bodyStrong else tokens.type.paneTitle, tokens.color.text, maxLines = 3, overflow = ELIDE_MIDDLE)
        KText(approvalLine(approval, nodes), if (compact) tokens.type.captionSmall else tokens.type.caption, tokens.color.dim, maxLines = 3)
        DecisionRow(approval, nodes, onDecide)
    }
}

@Composable
fun DecisionRow(approval: Approval, nodes: List<NodeInfo>, onDecide: (Decision) -> Unit) {
    val tokens = Kampr.tokens
    val ask = "${approval.asker}: ${approval.summary}"
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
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
