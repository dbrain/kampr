package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.rememberConversationPalette
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.PrimaryAction
import dev.kampr.shared.ui.QuietAction
import dev.kampr.shared.ui.edge

fun linesOf(comment: ReviewComment): String {
    val lines = if (comment.last > comment.first) "Lines ${comment.first}–${comment.last}" else "Line ${comment.first}"
    return if (comment.side == ReviewSide.Old) "$lines, removed" else lines
}

fun standingWords(standing: Standing): String? = when (standing) {
    Standing.InPlace -> null
    Standing.Moved -> "These lines have changed since"
    Standing.Outside -> "Not among the lines shown"
}

// Wide enough to read and no wider: on a desk the diff beside it is far wider than a sentence.
private val CARD = 640.dp

@Composable
private fun Card(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.md)
    Column(
        modifier.fillMaxWidth().background(rememberConversationPalette().codeBar).padding(horizontal = 10.dp, vertical = 8.dp),
    ) {
        Column(
            Modifier.widthIn(max = CARD).fillMaxWidth().background(tokens.color.raise, shape).edge(tokens.card, shape).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            content = content,
        )
    }
}

@Composable
internal fun CommentCard(comment: ReviewComment, standing: Standing, onEdit: () -> Unit, onRemove: () -> Unit) {
    val tokens = Kampr.tokens
    Card {
        DisableSelection {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    KText(linesOf(comment), tokens.type.captionSmall, tokens.color.dim)
                    standingWords(standing)?.let { KText(it, tokens.type.micro, tokens.color.working) }
                }
                GlyphTarget(KamprIcons.pencil, "Edit the comment on ${comment.where}", tokens.color.dim, onEdit, target = LANDSCAPE_TOUCH, glyph = 14.dp)
                GlyphTarget(KamprIcons.cross, "Delete the comment on ${comment.where}", tokens.color.dim, onRemove, target = LANDSCAPE_TOUCH, glyph = 14.dp)
            }
        }
        if (standing != Standing.InPlace) Quoted(comment)
        KText(comment.said, tokens.type.caption, tokens.color.text, maxLines = Int.MAX_VALUE)
    }
}

@Composable
internal fun Quoted(comment: ReviewComment) {
    val tokens = Kampr.tokens
    KText(comment.lines.joinToString("\n"), tokens.code(tokens.type.captionSmall), tokens.color.mute, maxLines = 4)
}

@Composable
internal fun CommentEditor(state: Reading, comment: ReviewComment) {
    val tokens = Kampr.tokens
    val writing = state.writing ?: return
    val focus = remember(writing) { FocusRequester() }
    val whole = remember(writing) { BringIntoViewRequester() }
    LaunchedEffect(focus) {
        withFrameNanos { }
        val _ = runCatching { focus.requestFocus() }
        // Focus brings the words into view and leaves the buttons under them out of it.
        whole.bringIntoView()
    }
    Card(Modifier.bringIntoViewRequester(whole)) {
        KText(linesOf(comment), tokens.type.captionSmall, tokens.color.dim)
        TextArea("What should change here?", writing.words, Modifier.focusRequester(focus), lines = 2..8, label = "Comment on ${comment.where}", onSubmit = state::keep)
        Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            QuietAction("Cancel", state::leave, Modifier.widthIn(min = 88.dp), label = "Cancel the comment")
            PrimaryAction("Add comment", state::keep, Modifier.widthIn(min = 124.dp), style = tokens.type.buttonSmall, vertical = 10.dp, enabled = writing.words.text.isNotBlank())
        }
    }
}
