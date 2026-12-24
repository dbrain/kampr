package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.FilesIcons
import dev.kampr.conversation.rememberConversationPalette
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.GitOp

// Staging a conflicted file is how git is told it is resolved.
@Composable
internal fun StageGlyph(work: RepoWork, entry: GitEntry) {
    val staged = entry.area == Area.Staged
    if (entry.area == Area.Committed || !work.can(if (staged) GitOp.UNSTAGE else GitOp.STAGE)) return
    val label = when (entry.area) {
        Area.Staged -> "Unstage ${entry.path}"
        Area.Conflicted -> "Mark ${entry.path} resolved"
        else -> "Stage ${entry.path}"
    }
    GlyphTarget(
        if (staged) FilesIcons.unstage else FilesIcons.stage,
        label,
        if (staged) Kampr.tokens.color.dim else Kampr.tokens.color.accent,
        { if (staged) work.unstage(listOf(entry)) else work.stage(listOf(entry)) },
        target = LANDSCAPE_TOUCH,
        glyph = 16.dp,
        enabled = work.busy == null,
    )
}

@Composable
internal fun DiscardGlyph(work: RepoWork, entry: GitEntry) {
    if (entry.area == Area.Staged || entry.area == Area.Conflicted || entry.area == Area.Committed || !work.can(GitOp.DISCARD)) return
    val label = if (entry.area == Area.Untracked) "Delete ${entry.path}" else "Discard the changes to ${entry.path}"
    GlyphTarget(KamprIcons.restore, label, Kampr.tokens.color.dim, { work.discard(entry) }, target = LANDSCAPE_TOUCH, glyph = 15.dp, enabled = work.busy == null)
}

@Composable
internal fun EntryActions(state: Reading, entry: GitEntry, ready: Patched.Ready?, wide: Boolean) {
    if (wide) DiscardGlyph(state.work, entry)
    StageGlyph(state.work, entry)
    if (ready == null) return
    val viewed = state.viewed(entry)
    GlyphTarget(
        if (viewed) FilesIcons.read else FilesIcons.unread,
        if (viewed) "Mark ${entry.path} as not viewed" else "Mark ${entry.path} as viewed",
        if (viewed) Kampr.tokens.color.done else Kampr.tokens.color.mute,
        { state.view(entry, !viewed) },
        target = LANDSCAPE_TOUCH,
        glyph = 16.dp,
    )
}

@Composable
internal fun HunkBar(state: Reading, sheet: Sheet, hunk: Piece.Hunk, onGap: (Int) -> Unit) {
    val tokens = Kampr.tokens
    val entry = sheet.entry
    val hidden = state.book.gaps(entry).getOrNull(hunk.at)?.size ?: 0
    val text = (sheet.patch as? Patched.Ready)?.text
    val palette = rememberConversationPalette()
    DisableSelection {
        Row(Modifier.fillMaxWidth().background(palette.hunkGround), verticalAlignment = Alignment.CenterVertically) {
            if (hidden > 0) Opener(counted(hidden, "line"), "Open lines above change ${hunk.at + 1} of ${entry.path}, $hidden hidden") { onGap(hunk.at) }
            KText(
                hunk.row.context.ifEmpty { hunk.row.range?.let { "@@ $it @@" } ?: "@@" },
                tokens.code(tokens.type.captionSmall),
                tokens.color.mute,
                Modifier.weight(1f).padding(horizontal = 10.dp, vertical = 5.dp),
                overflow = TextOverflow.Ellipsis,
            )
            if (text == null || !state.work.can(GitOp.APPLY)) return@Row
            val lines = hunkLines(sheet.rows, hunk.at)
            val staged = entry.area == Area.Staged
            if (!staged) HunkVerb("Discard", "Discard change ${hunk.at + 1} of ${entry.path}", tokens.color.dim) { state.work.discard(entry, text, lines, "this change") }
            HunkVerb(if (staged) "Unstage" else "Stage", "${if (staged) "Unstage" else "Stage"} change ${hunk.at + 1} of ${entry.path}", tokens.color.accent) { state.work.move(entry, text, lines) }
        }
    }
}

@Composable
internal fun BelowBar(state: Reading, sheet: Sheet, onGap: (Int) -> Unit) {
    val gap = state.book.gaps(sheet.entry).lastOrNull() ?: return
    DisableSelection {
        Row(Modifier.fillMaxWidth().background(rememberConversationPalette().hunkGround)) {
            Opener(gap.size?.let { counted(it, "line") } ?: "More lines", "Open lines below the last change of ${sheet.entry.path}") { onGap(gap.at) }
        }
    }
}

@Composable
private fun Opener(text: String, label: String, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier.touchable(LANDSCAPE_TOUCH).action(label, onClick).padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconGlyph(FilesIcons.more, 13.dp, tokens.color.accent)
        KText(text, tokens.type.captionSmall, tokens.color.accent)
    }
}

@Composable
internal fun HunkVerb(text: String, label: String, tint: Color, onClick: () -> Unit) {
    Row(Modifier.touchable(LANDSCAPE_TOUCH).action(label, onClick).padding(horizontal = 9.dp), verticalAlignment = Alignment.CenterVertically) {
        KText(text, Kampr.tokens.type.buttonSmall, tint)
    }
}
