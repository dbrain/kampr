package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.baseName
import dev.kampr.shared.review.Review
import dev.kampr.shared.review.commentCount
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.CloseAction
import dev.kampr.shared.ui.CommandButton
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.edgeTop
import dev.kampr.shared.wire.GitOp

@Composable
internal fun Foot(content: @Composable RowScope.() -> Unit) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    Row(
        Modifier.fillMaxWidth().background(tokens.color.bar).edgeTop()
            .absolutePadding(left = 14.dp + safe.left, right = 8.dp + safe.right, top = 8.dp, bottom = 8.dp + safe.bottom),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        content = content,
    )
}

// What can be done with the lines picked. At the foot and not beside them, so nothing moves under a
// drag.
@Composable
internal fun PickBar(state: Reading, sheet: Sheet, picked: Picked) {
    val lines = picked.lines(sheet.rows)
    if (lines.isEmpty()) return
    val tokens = Kampr.tokens
    val entry = sheet.entry
    val text = (sheet.patch as? Patched.Ready)?.text
    val changed = lines.any { it.changed }
    Foot {
        Column(Modifier.weight(1f)) {
            KText(counted(lines.size, "line"), tokens.type.captionSmall, tokens.color.text)
            KText(baseName(entry.path), tokens.type.micro, tokens.color.mute)
        }
        if (changed && text != null && state.work.can(GitOp.APPLY)) {
            val staged = entry.area == Area.Staged
            if (!staged) CommandButton("Discard", { state.work.discard(entry, text, lines, counted(lines.count { it.changed }, "line")) }, label = "Discard the picked lines")
            CommandButton(if (staged) "Unstage" else "Stage", { state.work.move(entry, text, lines) }, label = if (staged) "Unstage the picked lines" else "Stage the picked lines")
        }
        if (state.reviews) CommandButton("Comment", { state.comment(entry, lines) }, primary = true, label = "Comment on the picked lines")
        CloseAction("Let the lines go", { state.picking.picked = null }, target = LANDSCAPE_TOUCH)
    }
}

@Composable
internal fun ReviewBar(review: Review, onOpen: () -> Unit) {
    val tokens = Kampr.tokens
    Foot {
        Column(Modifier.weight(1f)) {
            KText(commentCount(review.comments.size), tokens.type.captionSmall, tokens.color.text)
            KText("Kept on this device until sent", tokens.type.micro, tokens.color.mute)
        }
        CommandButton("Finish review", onOpen, primary = true, label = "Finish the review, ${commentCount(review.comments.size)}")
    }
}

@Composable
internal fun Notices(work: RepoWork) {
    val tokens = Kampr.tokens
    val browser = LocalUriHandler.current
    work.refusal?.let { refusal ->
        val advice = adviceFor(refusal.code)
        Row(Modifier.fillMaxWidth().background(tokens.color.blockedBg).padding(start = 14.dp, end = 4.dp, top = 8.dp, bottom = 8.dp)) {
            SelectionContainer(Modifier.weight(1f)) {
                Column(Modifier.announce("${refusal.doing} was refused. ${advice.orEmpty()} ${refusal.said}", urgent = true), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    KText("${refusal.doing} was refused", tokens.type.captionSmall, tokens.color.blocked)
                    advice?.let { KText(it, tokens.type.captionSmall, tokens.color.text, maxLines = 4) }
                    KText(refusal.said, tokens.code(tokens.type.captionSmall), tokens.color.dim, maxLines = 14)
                }
            }
            CloseAction("Put the refusal away", { work.refusal = null }, target = LANDSCAPE_TOUCH)
        }
    }
    work.opened?.let { url ->
        Said("The pull request is open") { CommandButton("Open it", { browser.openUri(url) }, primary = true, label = "Open the pull request in the browser") }
    }
    work.note?.let { note -> Said(note) { CloseAction("Put the note away", { work.note = null }, target = LANDSCAPE_TOUCH) } }
}

@Composable
internal fun Said(text: String, action: @Composable () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier.fillMaxWidth().background(tokens.color.accentSoft).padding(start = 14.dp, end = 4.dp, top = 2.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        KText(text, tokens.type.captionSmall, tokens.color.text, Modifier.weight(1f).announce(text), maxLines = 3)
        action()
    }
}
