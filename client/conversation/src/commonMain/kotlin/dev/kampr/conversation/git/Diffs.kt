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
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.message
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.Chip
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
