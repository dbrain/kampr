package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.LayoutChoice
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.SplitRow
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.message
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.Chip
import dev.kampr.shared.ui.DiffSpot
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalDiffLayout

// The list is still short while the files are read, so the one asked for reaches the top only once
// what follows it has come.
@Composable
internal fun GoTo(target: String?, sheets: List<Sheet>, list: LazyListState, lead: Int, onThere: () -> Unit) {
    LaunchedEffect(target, sheets) {
        val start = target?.let { startOf(sheets, it) } ?: return@LaunchedEffect
        list.scrollToItem(start + lead)
        if (list.firstVisibleItemIndex == start + lead || sheets.all { it.patch != null }) onThere()
    }
}

// The same for some lines of one file, which are picked so that they are plain to see.
@Composable
internal fun GoToLines(spot: DiffSpot?, state: Reading, sheets: List<Sheet>, list: LazyListState, lead: Int, split: Boolean, onThere: () -> Unit) {
    LaunchedEffect(spot, sheets) {
        val sheet = spot?.let { sheets.firstOrNull { sheet -> sheet.entry.path == it.path } } ?: return@LaunchedEffect
        if (sheet.folded) return@LaunchedEffect state.fold(sheet.entry, false)
        if (sheet.patch == null) return@LaunchedEffect
        val last = sheet.rows.lineAt(spot.side, spot.last)
        val first = sheet.rows.lineAt(spot.side, spot.first) ?: last
        val at = sheet.pieces.indexOfFirst { it.holds(first) }.coerceAtLeast(0)
        val from = first?.ref
        val to = last?.ref
        if (from != null && to != null) state.pick(Picked(sheet.entry.id, from, to, spot.side.takeIf { split }))
        list.scrollToItem((startOf(sheets, sheet.entry.id) ?: 0) + lead + (at - LINES_OVER).coerceAtLeast(0))
        onThere()
    }
}

// What stays above the lines gone to, the file's own header being over the first of them.
private const val LINES_OVER = 2

private fun Piece.holds(line: PatchRow.Line?): Boolean = line != null && when (this) {
    is Piece.One -> row === line
    is Piece.Two -> (row as? SplitRow.Pair)?.let { it.left === line || it.right === line } == true
    else -> false
}

@Composable
internal fun Diffs(
    state: Reading,
    sheets: List<Sheet>,
    list: LazyListState,
    split: Boolean,
    wide: Boolean,
    generation: Any,
    send: (() -> Unit)?,
    modifier: Modifier,
    head: DiffHead? = null,
) {
    val layout = LocalDiffLayout.current
    val tokens = Kampr.tokens
    Column(modifier.fillMaxHeight()) {
        if (sheets.isNotEmpty()) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                LayoutChoice(split, layout::choose, if (wide) Modifier.width(220.dp) else Modifier.weight(1f))
                Chip("Ignore space", state.ignoreSpace, { state.ignoreSpace = !state.ignoreSpace }, label = "Ignore whitespace")
                val viewed = sheets.count { state.viewed(it.entry) }
                KText(if (wide) "$viewed of ${sheets.size} viewed" else "$viewed/${sheets.size}", tokens.type.captionSmall, tokens.color.mute)
            }
        }
        if (sheets.isEmpty() && head == null) {
            KText("There are no changes to read.", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(16.dp).weight(1f))
        } else {
            DiffList(state, sheets, list, split, wide, generation, Modifier.weight(1f), head)
        }
        val picked = state.picking.picked
        val sheet = picked?.let { sheets.firstOrNull { sheet -> sheet.entry.id == it.entry } }
        if (picked != null && sheet != null) {
            PickBar(state, sheet, picked)
        } else if (send != null) {
            ReviewBar(state.desk.reviews.of(state.key), send)
        }
    }
}

@Composable
internal fun ReviewAsk(node: String, state: Reading, entries: List<GitEntry>, breakpoint: Breakpoint, onDone: () -> Unit) {
    val reviews = state.desk.reviews
    ReviewSheet(
        reviews.of(state.key),
        state.key.branch,
        state.desk.reviewers(node, state.key.root),
        { comment -> wordsOn(state, entries, comment) },
        breakpoint,
        onNote = { reviews.note(state.key, it) },
        onRemove = state::remove,
        onSend = { to ->
            state.desk.send(to.pane, reviews.of(state.key).message(state.key.branch)).also { left ->
                if (left) {
                    reviews.clear(state.key)
                    state.work.note = "Review sent to ${to.name}"
                    onDone()
                }
            }
        },
        onDismiss = onDone,
    )
}

// A comment made on another diff says which, since this one cannot say whether its lines still stand.
private fun wordsOn(state: Reading, entries: List<GitEntry>, comment: ReviewComment): String? {
    if (comment.of != state.of) return madeOn(comment.of)
    val homes = entries.filter { it.path == comment.path }.ifEmpty { return "This file is no longer among the changes" }
    val read = homes.map { state.book.rows(it) }.filter { it.isNotEmpty() }
    return read.map { standing(comment, it) }.minByOrNull { it.ordinal }?.let(::standingWords)
}
