package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.kampr.shared.review.Review
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.commentCount
import dev.kampr.shared.review.ordered
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BottomSheet
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LabelText
import dev.kampr.shared.ui.OnTyped
import dev.kampr.shared.ui.Reviewer
import dev.kampr.shared.ui.SheetActions
import dev.kampr.shared.ui.SheetHeader
import dev.kampr.shared.ui.TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable

@Composable
internal fun ReviewSheet(
    review: Review,
    branch: String,
    reviewers: List<Reviewer>,
    wordsOf: (ReviewComment) -> String?,
    breakpoint: Breakpoint,
    onNote: (String) -> Unit,
    onRemove: (ReviewComment) -> Unit,
    onSend: (Reviewer) -> Boolean,
    onDismiss: () -> Unit,
) {
    val tokens = Kampr.tokens
    val note = rememberTextFieldState(review.note)
    OnTyped(note) { _, now -> onNote(now) }
    var chosen by remember { mutableStateOf(reviewers.firstOrNull { it.here }?.pane) }
    var stuck by remember { mutableStateOf(false) }
    val to = reviewers.firstOrNull { it.pane == chosen }
    BottomSheet(breakpoint, onDismiss, wideWidth = 600.dp) {
        SheetHeader("Finish the review", "${commentCount(review.comments.size)} on $branch", null, onDismiss, dismiss = "Close the review")
        Column(Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            for (comment in review.ordered()) CommentLine(comment, wordsOf(comment)) { onRemove(comment) }
            TextArea("An overall note, if there is one", note, lines = 2..6, label = "Overall note")
            SendTo(reviewers, chosen) { chosen = it }
            if (stuck) KText("Not sent: there is no connection to the node. The review is kept.", tokens.type.captionSmall, tokens.color.blocked, maxLines = 3)
        }
        SheetActions(
            "Send",
            { if (to != null) stuck = !onSend(to) },
            onCancel = onDismiss,
            cancel = "Not yet",
            enabled = to != null && !to.asking && !review.isEmpty,
            confirmLabel = to?.let { "Send the review to ${it.name}" },
        )
    }
}

@Composable
private fun CommentLine(comment: ReviewComment, words: String?, onRemove: () -> Unit) {
    val tokens = Kampr.tokens
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            KText(comment.where, tokens.type.captionSmall, tokens.color.accent)
            words?.let { KText(it, tokens.type.micro, tokens.color.working) }
            KText(comment.said, tokens.type.caption, tokens.color.text, maxLines = 4)
        }
        GlyphTarget(KamprIcons.cross, "Take out the comment on ${comment.where}", tokens.color.mute, onRemove, target = LANDSCAPE_TOUCH, glyph = 14.dp)
    }
}

@Composable
internal fun SendTo(reviewers: List<Reviewer>, chosen: String?, onChoose: (String) -> Unit) {
    val tokens = Kampr.tokens
    LabelText("Send to", tokens.type.micro, tokens.color.mute)
    if (reviewers.isEmpty()) KText("No agent is running on a machine this device can reach.", tokens.type.captionSmall, tokens.color.dim, maxLines = 3)
    Column { for (reviewer in reviewers) AgentRow(reviewer, reviewer.pane == chosen) { onChoose(reviewer.pane) } }
}

@Composable
private fun AgentRow(reviewer: Reviewer, chosen: Boolean, onChoose: () -> Unit) {
    val tokens = Kampr.tokens
    val facts = listOfNotNull(
        reviewer.agent,
        "working in this repository".takeIf { reviewer.here },
        "waiting on an answer, so it cannot take this yet".takeIf { reviewer.asking },
    ).joinToString(" · ")
    Row(
        Modifier.fillMaxWidth().touchable(TOUCH).action("${reviewer.name}, $facts", onChoose, role = Role.RadioButton, selected = chosen),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        IconGlyph(if (chosen) KamprIcons.done else KamprIcons.chat, 15.dp, if (chosen) tokens.color.accent else tokens.color.mute)
        Column(Modifier.weight(1f)) {
            KText(reviewer.name, tokens.type.caption, tokens.color.text)
            KText(facts, tokens.type.micro, if (reviewer.asking) tokens.color.blocked else tokens.color.mute)
        }
    }
}
