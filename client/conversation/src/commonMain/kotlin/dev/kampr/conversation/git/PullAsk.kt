package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.name
import dev.kampr.shared.review.PullPicks
import dev.kampr.shared.review.message
import dev.kampr.shared.review.things
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.BottomSheet
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LabelText
import dev.kampr.shared.ui.OnTyped
import dev.kampr.shared.ui.Reviewer
import dev.kampr.shared.ui.SheetActions
import dev.kampr.shared.ui.SheetHeader
import dev.kampr.shared.wire.BranchPull

// Other people's words on their way to an agent, so the whole message stands here before it goes.
@Composable
internal fun PullAsk(
    pull: BranchPull,
    picks: PullPicks,
    reviewers: List<Reviewer>,
    breakpoint: Breakpoint,
    onNote: (String) -> Unit,
    onSend: (Reviewer, String) -> Boolean,
    onDismiss: () -> Unit,
) {
    val tokens = Kampr.tokens
    val note = rememberTextFieldState(picks.note)
    OnTyped(note) { _, now -> onNote(now) }
    var chosen by remember { mutableStateOf(reviewers.firstOrNull { it.here }?.pane) }
    var stuck by remember { mutableStateOf(false) }
    val to = reviewers.firstOrNull { it.pane == chosen }
    val things = pull.things().filter(picks::has)
    val message = pull.message(things, note.text.toString())
    BottomSheet(breakpoint, onDismiss, wideWidth = 640.dp) {
        SheetHeader("Send to an agent", "${counted(things.size, "thing")} from ${pull.name}", null, onDismiss, dismiss = "Close without sending")
        Column(Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            TextArea("What you want done about it, if it needs saying", note, lines = 2..6, label = "What you add")
            SendTo(reviewers, chosen) { chosen = it }
            if (stuck) KText("Not sent: there is no connection to the node. What you picked is kept.", tokens.type.captionSmall, tokens.color.blocked, maxLines = 3)
            LabelText("The whole message", tokens.type.micro, tokens.color.mute)
            KText(
                message,
                tokens.code(tokens.type.captionSmall),
                tokens.color.dim,
                Modifier.fillMaxWidth().background(tokens.color.surface2, RoundedCornerShape(tokens.radii.sm)).padding(12.dp),
                maxLines = Int.MAX_VALUE,
            )
        }
        SheetActions(
            "Send",
            { if (to != null) stuck = !onSend(to, message) },
            onCancel = onDismiss,
            cancel = "Not yet",
            enabled = to != null && !to.asking && things.isNotEmpty(),
            confirmLabel = to?.let { "Send this to ${it.name}" },
        )
    }
}
