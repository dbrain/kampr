package dev.kampr.conversation.diff

import dev.kampr.shared.review.ReviewSide

// How many lines one press opens. A gap little bigger than that opens whole, so no press is left
// that would show two or three.
private const val STEP = 20
private const val WHOLE = STEP + STEP / 2

// The lines a patch leaves out above hunk `at`, or below its last one where `at` is the number of
// hunks. `size` is null until the file has been read and says how far it goes on.
data class Gap(val at: Int, val size: Int?)

// `file` is the whole of one side. The lines between hunks are the same in both, so either will do.
class WholeFile(val side: ReviewSide, val lines: List<String>)

fun openMore(gap: Gap, opened: Int): Int = if (gap.size != null && gap.size - opened <= WHOLE) gap.size else opened + STEP

private class Bounds(val old: Int, val new: Int)

// Each hunk's gap, then the one after the last. A last hunk with less than git's three lines of
// context under it stops where the file does.
fun gapsOf(rows: List<PatchRow>, file: WholeFile? = null): List<Gap> {
    val starts = startsOf(rows) ?: return emptyList()
    val after = endOf(rows)
    val gaps = starts.mapIndexed { at, start -> Gap(at, (start.new - (after.getOrNull(at - 1)?.new ?: 1)).coerceAtLeast(0)) }
    val end = after.last()
    val below = file?.let { (it.lines.size - (if (it.side == ReviewSide.New) end.new else end.old) + 1).coerceAtLeast(0) }
    val trailing = rows.takeLastWhile { it is PatchRow.Line && it.kind == LineKind.Context }.size
    return gaps + Gap(starts.size, if (trailing < 3) 0 else below)
}

// The rows with `opened` lines of each gap put back: the ones nearest the hunk below a gap, and the
// first ones after the last hunk.
fun openGaps(rows: List<PatchRow>, file: WholeFile?, opened: Map<Int, Int>): List<PatchRow> {
    if (file == null || opened.isEmpty()) return rows
    val starts = startsOf(rows) ?: return rows
    val gaps = gapsOf(rows, file)
    fun lines(from: Bounds, count: Int): List<PatchRow.Line> = (0 until count).mapNotNull { at ->
        val number = (if (file.side == ReviewSide.New) from.new else from.old) + at
        file.lines.getOrNull(number - 1)?.let { PatchRow.Line(LineKind.Context, it, from.old + at, from.new + at) }
    }
    return buildList {
        var hunk = -1
        for (row in rows) {
            add(row)
            if (row !is PatchRow.Hunk) continue
            hunk++
            val count = minOf(opened[hunk] ?: 0, gaps[hunk].size ?: 0)
            val start = starts[hunk]
            addAll(lines(Bounds(start.old - count, start.new - count), count))
        }
        addAll(lines(endOf(rows).last(), minOf(opened[starts.size] ?: 0, gaps.last().size ?: 0)))
    }
}

private val STARTS = Regex("""^-(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))?$""")

private fun startsOf(rows: List<PatchRow>): List<Bounds>? {
    val hunks = rows.filterIsInstance<PatchRow.Hunk>().ifEmpty { return null }
    return hunks.map { hunk ->
        val (old, oldCount, new, newCount) = hunk.range?.let(STARTS::find)?.destructured ?: return null
        Bounds(old.toInt() + if (oldCount == "0") 1 else 0, new.toInt() + if (newCount == "0") 1 else 0)
    }
}

// The line each hunk would go on to.
private fun endOf(rows: List<PatchRow>): List<Bounds> {
    val out = mutableListOf<Bounds>()
    val starts = startsOf(rows).orEmpty()
    for (row in rows) {
        when {
            row is PatchRow.Hunk -> out += starts[out.size]

            row is PatchRow.Line && out.isNotEmpty() -> {
                val at = out.removeAt(out.lastIndex)
                out += Bounds(at.old + if (row.kind == LineKind.Added) 0 else 1, at.new + if (row.kind == LineKind.Removed) 0 else 1)
            }
        }
    }
    return out
}
