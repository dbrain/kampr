package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.QuietAction
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.Turn

// `turn.kind`s this client writes and the wire never carries, for a reply it has sent and the
// harness has not yet been seen to take. Not a record, and not queued either: nothing on the pane
// has said it has the words at all. A delivered one has none — the harness said it took the words
// (`convo.heard`), so it is the operator's turn until its record takes its place.
const val SENDING = "sending"
const val UNDELIVERED = "undelivered"
const val UNSEEN = "unseen"

fun sendingTurn(send: PendingSend): Turn = Turn(
    id = "sending:${send.id}",
    role = "user",
    blocks = listOf(Block.Md(send.text.replace("\u001b[200~", "").replace("\u001b[201~", " ").trim())),
    kind = when (send.state) {
        PendingSend.State.Sending -> SENDING
        PendingSend.State.Undelivered -> UNDELIVERED
        PendingSend.State.Unseen -> UNSEEN
        PendingSend.State.Delivered -> null
    },
)

// Drawn as the user turn it is standing in for, so the record that replaces it lands where it is.
// The offer to try again is a row of its own under it, and only on a reply that needs one.
@Composable
fun SendingCard(
    send: PendingSend,
    agent: String?,
    now: Double,
    attachments: AttachmentStore,
    onResend: () -> Unit,
    onDismiss: () -> Unit,
    onUnqueue: (() -> Unit)? = null,
) {
    val turn = sendingTurn(send)
    val offers = when {
        onUnqueue != null -> listOf(Triple("Remove", "Take this queued message back", onUnqueue))

        send.state == PendingSend.State.Sending || send.state == PendingSend.State.Delivered -> emptyList()

        else -> listOf(
            Triple("Dismiss", "Dismiss this reply", onDismiss),
            Triple("Resend", "Resend this reply", onResend),
        )
    }
    TurnView(
        turn,
        "",
        emptyList(),
        {},
        attachments = attachments,
        now = now,
        agent = agent,
        edge = if (offers.isEmpty()) BlockEdge.Only else BlockEdge.Head,
    )
    if (offers.isEmpty()) return
    DisableSelection {
        Row(
            Modifier.fillMaxWidth().padding(bottom = BLOCK_GAP),
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            send.why?.let { KText(it, Kampr.tokens.type.caption, Kampr.tokens.color.dim, Modifier.weight(1f), maxLines = 3) }
            for ((word, label, act) in offers) QuietAction(word, act, label = label)
        }
    }
}
