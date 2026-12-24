package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.DiffHeader
import dev.kampr.conversation.diff.DiffLook
import dev.kampr.conversation.diff.LineTouch
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.SideRow
import dev.kampr.conversation.diff.SplitRow
import dev.kampr.conversation.diff.UnifiedRow
import dev.kampr.conversation.diff.countsOf
import dev.kampr.conversation.diff.digitsOf
import dev.kampr.conversation.diff.gutterWidth
import dev.kampr.conversation.diff.rememberDiffLook
import dev.kampr.conversation.syntax.langOf
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalSafeArea
import kotlinx.coroutines.launch

// One file as the list draws it: its header, and under it its pieces unless it is folded.
@Stable
internal class Sheet(val entry: GitEntry, val patch: Patched?, val rows: List<PatchRow>, val pieces: List<Piece>, val look: DiffLook, val folded: Boolean) {
    val size: Int get() = 1 + if (folded) 0 else pieces.size.coerceAtLeast(1)
}

// What scrolls above the first file, and how many list items it is.
internal class DiffHead(val size: Int, val content: LazyListScope.() -> Unit)

// Which list item each file starts at, after whatever heads the list.
internal fun startOf(sheets: List<Sheet>, entry: String): Int? {
    var at = 0
    for (sheet in sheets) {
        if (sheet.entry.id == entry) return at
        at += sheet.size
    }
    return null
}

@Composable
internal fun rememberSheets(state: Reading, entries: List<GitEntry>, comments: List<ReviewComment>, split: Boolean): List<Sheet> {
    val look = rememberDiffLook(emptyList(), null)
    // A file staged and edited again is here twice, and a comment on it belongs to one of them: the
    // one that still has its lines.
    val placed = comments.filter { it.of == state.of }.groupBy { comment ->
        val homes = entries.filter { it.path == comment.path }
        (homes.firstOrNull { standing(comment, state.book.rows(it)) == Standing.InPlace } ?: homes.firstOrNull())?.id
    }
    return entries.map { entry ->
        key(entry.id) {
            val patch = state.book.of(entry)
            val rows = state.book.rows(entry)
            val writing = state.writing?.takeIf { it.entry == entry.id }?.comment
            val said = placed[entry.id].orEmpty()
            val below = state.book.gaps(entry).lastOrNull()?.let { it.size != 0 } == true
            val folded = state.folded(entry)
            remember(patch, rows, writing, said, below, split, look, folded) {
                Sheet(entry, patch, rows, piecesOf(rows, split, said, writing, below, (patch as? Patched.Ready)?.note), look.copy(lang = langOf(entry.path), digits = digitsOf(rows)), folded)
            }
        }
    }
}

// Read at once, so what has been viewed and where each comment stands are known without scrolling
// there. Past this many, a file is read as it comes on screen.
private const val EAGER = 60

private const val NO_LINES = "No lines to show: the file is binary, empty, or only its mode or name changed."

@Composable
internal fun DiffList(state: Reading, sheets: List<Sheet>, list: LazyListState, split: Boolean, wide: Boolean, generation: Any, modifier: Modifier = Modifier, head: DiffHead? = null) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val pad = if (wide) 12.dp else 0.dp
    val shown by rememberUpdatedState(sheets)
    val lead = head?.size ?: 0
    val edge = pad + if (wide) 0.dp else safe.left

    LaunchedEffect(state, sheets.map { it.entry }, generation, state.ignoreSpace) {
        for (sheet in sheets.take(EAGER)) launch { state.book.read(sheet.entry, state.ignoreSpace) }
    }

    SelectionContainer(modifier) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val width = maxWidth - edge - pad - safe.right
            fun spot(at: Offset, near: Spot?): Spot? {
                val index = list.itemAt(at.y) ?: return null
                return with(density) { spotAt(shown, index - lead, at.x.toDp() - edge, width, split, near) }
            }
            LazyColumn(
                Modifier.fillMaxSize().then(
                    if (!state.picks) Modifier else Modifier.picksLines(split to maxWidth, ::spot, { state.press(it) }, { from, to -> state.drag(from, to) }),
                ),
                state = list,
                contentPadding = PaddingValues(start = edge, end = pad + safe.right, bottom = 24.dp + safe.bottom),
            ) {
                head?.content?.invoke(this)
                for ((at, sheet) in sheets.withIndex()) {
                    val entry = sheet.entry
                    val ready = sheet.patch as? Patched.Ready
                    stickyHeader(key = entry.id, contentType = "header") {
                        if (at >= EAGER) LaunchedEffect(entry, generation, state.ignoreSpace) { state.book.read(entry, state.ignoreSpace) }
                        DiffHeader(
                            entry.path,
                            entry.letter,
                            remember(ready) { countsOf(ready?.rows.orEmpty()) },
                            Modifier.background(tokens.color.bg).padding(top = if (at == 0) 0.dp else 10.dp),
                            open = !sheet.folded,
                            onFold = { state.fold(entry, !sheet.folded) },
                            from = ready?.from,
                            onOpen = { state.openFile(entry) },
                        ) { EntryActions(state, entry, ready, wide) }
                    }
                    if (sheet.folded) continue
                    if (sheet.pieces.isEmpty()) {
                        item(key = "${entry.id}|none") {
                            val said = when (val patch = sheet.patch) {
                                null -> "Reading ${entry.path}…"
                                is Patched.Failed -> patch.reason
                                is Patched.Ready -> NO_LINES
                            }
                            DisableSelection { KText(said, tokens.type.captionSmall, tokens.color.mute, Modifier.padding(horizontal = 12.dp, vertical = 12.dp), maxLines = 4) }
                        }
                        continue
                    }
                    items(sheet.pieces.size, key = { "${entry.id}|${keyOf(sheet.pieces[it], it)}" }, contentType = { sheet.pieces[it]::class }) { row ->
                        PieceRow(state, sheet, sheet.pieces[row], split) { gap -> scope.launch { state.openGap(entry, gap) } }
                    }
                }
            }
        }
    }
}

// By the line and not by where it stands, so a comment or an opened gap above a row does not make it
// another row, and the list stays where the reader had it.
private fun keyOf(piece: Piece, at: Int): String = when (piece) {
    is Piece.Said -> "said-${piece.comment.id}"
    is Piece.Writing -> "writing"
    is Piece.Hunk -> "hunk-${piece.at}"
    is Piece.One -> (piece.row as? PatchRow.Line)?.ref?.let(::keyOf)
    is Piece.Two -> (piece.row as? SplitRow.Pair)?.let { it.right?.ref ?: it.left?.ref }?.let(::keyOf)
    is Piece.Note, Piece.Below -> null
} ?: "at-$at"

private fun keyOf(ref: LineRef) = "${ref.side}-${ref.number}"

@Composable
private fun PieceRow(state: Reading, sheet: Sheet, piece: Piece, split: Boolean, onGap: (Int) -> Unit) {
    val entry = sheet.entry
    val touch = if (!state.picks) {
        null
    } else {
        remember(state, sheet) {
            object : LineTouch {
                private fun half(left: Boolean?) = left?.let { if (it) ReviewSide.Old else ReviewSide.New }
                override fun picked(line: PatchRow.Line, left: Boolean?): Boolean = state.picking.picked
                    ?.takeIf { it.entry == entry.id && it.half == half(left) }
                    ?.let { line in state.pickedLines(it, sheet.rows) } == true
                override fun label(line: PatchRow.Line): String = when (val ref = line.ref) {
                    null -> "A line of ${entry.path}"
                    else -> "Pick ${if (ref.side == ReviewSide.Old) "removed line" else "line"} ${ref.number} of ${entry.path}"
                }
                override fun press(line: PatchRow.Line, left: Boolean?) {
                    line.ref?.let { state.press(Spot(entry.id, it, half(left))) }
                }
            }
        }
    }
    when (piece) {
        is Piece.One -> UnifiedRow(piece.row, sheet.look, touch = touch)

        is Piece.Two -> SideRow(piece.row, sheet.look, touch = touch)

        is Piece.Hunk -> HunkBar(state, sheet, piece, onGap)

        is Piece.Below -> BelowBar(state, sheet, onGap)

        is Piece.Note -> DisableSelection {
            KText(piece.text, Kampr.tokens.type.captionSmall, Kampr.tokens.color.mute, Modifier.padding(horizontal = 12.dp, vertical = 8.dp), maxLines = 3)
        }

        is Piece.Said -> CommentCard(piece.comment, piece.standing, { state.rewrite(entry, piece.comment) }, { state.remove(piece.comment) })

        is Piece.Writing -> CommentEditor(state, piece.comment)
    }
}

// The line whose numbers are at `x` of item `index`. A drag that has begun goes by the row alone, in
// the column it began in.
private fun spotAt(sheets: List<Sheet>, index: Int, x: Dp, width: Dp, split: Boolean, near: Spot?): Spot? {
    var at = index
    val sheet = sheets.firstOrNull { sheet -> (at < sheet.size).also { if (!it) at -= sheet.size } } ?: return null
    val piece = sheet.pieces.getOrNull(at - 1).takeUnless { at == 0 || sheet.folded } ?: return null
    val gutter = gutterWidth(sheet.look, split)
    val row = when (piece) {
        is Piece.One -> (piece.row as? PatchRow.Line).takeIf { near != null || x in 0.dp..gutter }?.let { it to null }

        is Piece.Two -> (piece.row as? SplitRow.Pair)?.let { pair ->
            val left = near?.let { it.half == ReviewSide.Old } ?: (x < width / 2)
            val from = if (left) 0.dp else width / 2
            val line = if (left) pair.left else pair.right
            line?.takeIf { near != null || x in from..from + gutter }?.let { it to if (left) ReviewSide.Old else ReviewSide.New }
        }

        else -> null
    } ?: return null
    return row.first.ref?.let { Spot(sheet.entry.id, it, row.second) }
}
