package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.Icon
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.Turn

// `turn.kind`s this client writes and the wire never carries, for a reply it has sent and the
// harness has not yet been seen to take. Not a record, and not queued either: nothing on the pane
// has said it has the words at all. A delivered one has none — the harness said it took the words
// (`convo.heard`), so it is the operator's turn until its record takes its place.
const val SENDING_ID = "sending:"
const val SENDING = "sending"
const val WITHDRAWING = "withdrawing"
const val UNDELIVERED = "undelivered"
const val UNSEEN = "unseen"

fun sendingTurn(send: PendingSend): Turn = Turn(
    id = SENDING_ID + send.id,
    role = "user",
    blocks = listOf(Block.Md(send.text.replace("\u001b[200~", "").replace("\u001b[201~", " ").trim())),
    kind = when (send.state) {
        PendingSend.State.Sending -> SENDING
        PendingSend.State.Queued -> QUEUED
        PendingSend.State.Withdrawing -> WITHDRAWING
        PendingSend.State.Undelivered -> UNDELIVERED
        PendingSend.State.Unseen -> UNSEEN
        PendingSend.State.Delivered, PendingSend.State.Kept -> null
    },
)

// Drawn as the user turn it is standing in for, so the record that replaces it lands where it is,
// with what can be done about it in the bubble's own head.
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
    val offers = when {
        onUnqueue != null -> listOf(Triple(ConversationIcons.close, "Take this queued message back", onUnqueue))

        send.state != PendingSend.State.Undelivered && send.state != PendingSend.State.Unseen -> emptyList()

        else -> listOf(
            Triple(ConversationIcons.resend, "Resend this reply", onResend),
            Triple(ConversationIcons.close, "Dismiss this reply", onDismiss),
        )
    }
    TurnView(
        sendingTurn(send),
        "",
        emptyList(),
        {},
        attachments = attachments,
        now = now,
        agent = agent,
        note = send.why,
        offers = if (offers.isEmpty()) {
            null
        } else {
            { for ((icon, label, act) in offers) HeadGlyph(icon, label, act) }
        },
    )
}

// Wide enough that, with the head's own gap, two of them are not pressed over the same place.
private val HEAD_GLYPH_WIDTH = 28.dp
private val HEAD_GLYPH_HEIGHT = 20.dp

// Pressed over more than it is drawn in: a head as tall as a touch target is a bubble mostly head.
@Composable
internal fun HeadGlyph(icon: Icon, label: String, onClick: () -> Unit) {
    Box(Modifier.size(HEAD_GLYPH_WIDTH, HEAD_GLYPH_HEIGHT), contentAlignment = Alignment.Center) {
        GlyphTarget(icon, label, Kampr.tokens.color.dim, onClick, Modifier.requiredSize(LANDSCAPE_TOUCH), target = LANDSCAPE_TOUCH, glyph = 11.dp)
    }
}
