package dev.kampr.conversation.git

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.conversation.diff.LineKind
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewSide

data class LineRef(val side: ReviewSide, val number: Int)

val PatchRow.Line.changed: Boolean get() = kind != LineKind.Context

// A line both sides have is the new side's.
val PatchRow.Line.ref: LineRef? get() = if (kind == LineKind.Removed) old?.let { LineRef(ReviewSide.Old, it) } else new?.let { LineRef(ReviewSide.New, it) }

// The line of one side that carries this number, one both sides have included.
fun List<PatchRow>.lineAt(side: ReviewSide, number: Int): PatchRow.Line? = firstNotNullOfOrNull { row ->
    (row as? PatchRow.Line)?.takeIf { if (side == ReviewSide.New) it.new == number else it.old == number }
}

// `half` is the column of a side-by-side diff the lines were picked in, which holds only its own.
data class Picked(val entry: String, val from: LineRef, val to: LineRef, val half: ReviewSide? = null)

fun Picked.lines(rows: List<PatchRow>): List<PatchRow.Line> {
    val lines = rows.filterIsInstance<PatchRow.Line>()
    val ends = listOf(from, to).map { ref -> lines.indexOfFirst { it.ref == ref } }
    if (ends.any { it < 0 }) return emptyList()
    return lines.subList(ends.min(), ends.max() + 1).filter {
        when (half) {
            null -> true
            ReviewSide.Old -> it.kind != LineKind.Added
            ReviewSide.New -> it.kind != LineKind.Removed
        }
    }
}

// Pressing another line of the same file reaches to it; pressing the one line picked lets it go.
fun Picked?.pressed(entry: String, ref: LineRef, half: ReviewSide?): Picked? = when {
    this == null || this.entry != entry || this.half != half -> Picked(entry, ref, ref, half)
    from == to && to == ref -> null
    else -> copy(to = ref)
}

// A comment is about one side. Where both were picked it is about what the lines are now.
fun commentOn(path: String, lines: List<PatchRow.Line>, id: String): ReviewComment? {
    val now = lines.filter { it.kind != LineKind.Removed && it.new != null }
    val on = now.ifEmpty { lines.filter { it.old != null } }.ifEmpty { return null }
    val refs = on.mapNotNull { it.ref }
    return ReviewComment(id, path, refs.first().side, refs.minOf { it.number }, refs.maxOf { it.number }, on.map { it.text }, "")
}

// Outside is a comment on lines the patch as drawn does not hold, so nothing says they changed.
enum class Standing { InPlace, Moved, Outside }

fun standing(comment: ReviewComment, rows: List<PatchRow>): Standing {
    val now = rows.filterIsInstance<PatchRow.Line>()
        .filter { if (comment.side == ReviewSide.New) it.kind != LineKind.Removed else it.kind != LineKind.Added }
        .associate { (if (comment.side == ReviewSide.New) it.new else it.old) to it.text }
    val lines = comment.lines.mapIndexed { at, text -> now[comment.first + at]?.let { it == text } }
    return when {
        false in lines -> Standing.Moved
        lines.all { it == true } -> Standing.InPlace
        else -> Standing.Outside
    }
}

@Stable
class Picking {
    var picked by mutableStateOf<Picked?>(null)
}
