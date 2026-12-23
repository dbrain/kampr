package dev.kampr.conversation.diff

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.CODE_LINK
import dev.kampr.conversation.ConversationPalette
import dev.kampr.conversation.files.drawn
import dev.kampr.conversation.files.rememberDigitWidth
import dev.kampr.conversation.highlight
import dev.kampr.conversation.markMatches
import dev.kampr.conversation.md.markUrls
import dev.kampr.conversation.rememberConversationPalette
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.typed
import dev.kampr.shared.ui.glyphFallback

// How the rows of one patch are drawn, worked out once for all of them.
@Immutable
internal data class DiffLook(
    val lang: String?,
    val query: String,
    val digits: Int,
    val glyph: Dp,
    val style: TextStyle,
    val palette: ConversationPalette,
)

@Composable
internal fun rememberDiffLook(rows: List<PatchRow>, lang: String?, query: String = "", style: TextStyle = Kampr.tokens.type.caption): DiffLook {
    val palette = rememberConversationPalette()
    val typed = Kampr.tokens.typed(style)
    val glyph = rememberDigitWidth(typed)
    val digits = remember(rows) { digitsOf(rows) }
    return remember(lang, query, digits, glyph, typed, palette) { DiffLook(lang, query, digits, glyph, typed, palette) }
}

internal fun digitsOf(rows: List<PatchRow>): Int {
    val widest = rows.maxOfOrNull { if (it is PatchRow.Line) maxOf(it.old ?: 0, it.new ?: 0) else 0 } ?: 0
    return if (widest == 0) 0 else widest.toString().length
}

@Composable
internal fun UnifiedRow(row: PatchRow, look: DiffLook, modifier: Modifier = Modifier, wrap: Boolean = true) {
    if (row !is PatchRow.Line) return Between(row, look, modifier, wrap)
    val numbers = if (look.digits == 0) "" else "${numbered(row.old, look)} ${numbered(row.new, look)} "
    Row(modifier.fillMaxWidth().ground(row, look)) {
        Gutter(numbers, row, look)
        Words(row, look, wrap, if (wrap) Modifier.weight(1f) else Modifier)
    }
}

@Composable
internal fun SideRow(row: SplitRow, look: DiffLook, modifier: Modifier = Modifier) {
    when (row) {
        is SplitRow.Whole -> Between(row.row, look, modifier, wrap = true)

        is SplitRow.Pair -> Row(modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
            Half(row.left, row.left?.old, look, Modifier.weight(1f))
            Box(Modifier.width(1.dp).fillMaxHeight().background(look.palette.rule))
            Half(row.right, row.right?.new, look, Modifier.weight(1f))
        }
    }
}

@Composable
private fun Half(line: PatchRow.Line?, number: Int?, look: DiffLook, modifier: Modifier) {
    if (line == null) return Box(modifier.fillMaxHeight().background(look.palette.codeBar))
    Row(modifier.fillMaxHeight().ground(line, look)) {
        Gutter(if (look.digits == 0) "" else "${numbered(number, look)} ", line, look)
        Words(line, look, wrap = true, Modifier.weight(1f))
    }
}

private fun numbered(number: Int?, look: DiffLook) = (number?.toString() ?: "").padStart(look.digits)

private fun Modifier.ground(line: PatchRow.Line, look: DiffLook): Modifier = when (line.kind) {
    LineKind.Added -> background(look.palette.addedGround)
    LineKind.Removed -> background(look.palette.removedGround)
    LineKind.Context -> this
}

// The numbers and the sign are one text, shaped once a row, and no part of what is copied.
@Composable
private fun Gutter(numbers: String, line: PatchRow.Line, look: DiffLook) {
    val mute = Kampr.tokens.color.mute
    val ink = when (line.kind) {
        LineKind.Added -> look.palette.added
        LineKind.Removed -> look.palette.removed
        LineKind.Context -> mute
    }
    val text = remember(numbers, line.kind, mute, ink) {
        buildAnnotatedString {
            append(numbers)
            append(line.kind.sign)
            addStyle(SpanStyle(color = mute), 0, numbers.length)
        }
    }
    DisableSelection {
        BasicText(
            text,
            Modifier.width(look.glyph * text.length + 12.dp).padding(start = 6.dp, end = 4.dp, top = 1.dp, bottom = 1.dp),
            style = look.style.copy(color = ink),
            softWrap = false,
        )
    }
}

@Composable
private fun Words(line: PatchRow.Line, look: DiffLook, wrap: Boolean, modifier: Modifier) {
    val text = remember(line, look) { wordsOf(line, look) }
    val style = look.style.copy(color = look.palette.plain)
    BasicText(text.glyphFallback(style), modifier.padding(end = 8.dp, top = 1.dp, bottom = 1.dp), style = style, softWrap = wrap)
}

private fun wordsOf(line: PatchRow.Line, look: DiffLook): AnnotatedString {
    val shown = drawn(line.text)
    val inked = highlight(shown.ifEmpty { " " }, look.lang, look.palette)
    val changed = line.beside?.let { changedIn(shown, drawn(it)) }.orEmpty()
    val marked = if (changed.isEmpty()) {
        inked
    } else {
        val ground = if (line.kind == LineKind.Added) look.palette.addedWord else look.palette.removedWord
        buildAnnotatedString {
            append(inked)
            for (part in changed) addStyle(SpanStyle(background = ground), part.first, part.last + 1)
        }
    }
    return marked.markUrls(CODE_LINK).markMatches(look.query, look.palette.match)
}

@Composable
private fun Between(row: PatchRow, look: DiffLook, modifier: Modifier, wrap: Boolean) {
    val tokens = Kampr.tokens
    val hunk = row as? PatchRow.Hunk
    val text = remember(row, look, tokens) {
        buildAnnotatedString {
            when (row) {
                is PatchRow.Hunk -> {
                    row.range?.let { append("@@ $it @@") } ?: append("@@")
                    addStyle(SpanStyle(color = look.palette.hunk), 0, length)
                    if (row.context.isNotEmpty()) append(" ${row.context}")
                }

                is PatchRow.Note -> append(row.text)

                is PatchRow.Line -> append(row.text)
            }
        }
    }
    val style = look.style.copy(color = if (hunk != null) tokens.color.dim else tokens.color.mute)
    val ground: Color = if (hunk != null) look.palette.hunkGround else look.palette.codeBar
    DisableSelection {
        BasicText(
            text.glyphFallback(style),
            modifier.fillMaxWidth().background(ground).padding(horizontal = 8.dp, vertical = 3.dp),
            style = style,
            softWrap = wrap,
        )
    }
}
