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
    else -> approval.action.replaceFirstChar(Char::uppercase)
}

fun approvalWhere(approval: Approval, nodes: List<NodeInfo>): String = listOfNotNull(
    nodes.firstOrNull { it.id == approval.node }?.name ?: approval.node,
    approval.cwd,
).joinToString(" · ")

// An agent's ask, beside the blocked panes but not one of them: there is no pane to open, only an
// answer to give, so the answer is the card.
@Composable
fun ApprovalNotice(approval: Approval, nodes: List<NodeInfo>, compact: Boolean, onDecide: (Decision) -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(if (compact) tokens.radii.md else tokens.radii.lg)
    val where = approvalWhere(approval, nodes)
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
        KText("${approvalWhat(approval)} · $where", if (compact) tokens.type.captionSmall else tokens.type.caption, tokens.color.dim, maxLines = 2)
        DecisionRow(approval, where, onDecide)
    }
}

@Composable
fun DecisionRow(approval: Approval, where: String, onDecide: (Decision) -> Unit) {
    val tokens = Kampr.tokens
    val ask = "${approval.asker}: ${approval.summary}"
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        PrimaryAction("Allow", { onDecide(Decision.Allow) }, Modifier.weight(1f), tokens.type.buttonSmall, 10.dp, label = "Allow $ask")
        QuietAction(
            "Always",
            { onDecide(Decision.Always) },
            Modifier.weight(1f),
            label = if (approval.action == "start") "Always allow ${approval.grant} to run in $where" else "Always allow ${approval.grant} this on ${where.substringBefore(" · ")}",
        )
        QuietAction("Deny", { onDecide(Decision.Deny) }, Modifier.weight(1f), label = "Deny $ask")
    }
}
