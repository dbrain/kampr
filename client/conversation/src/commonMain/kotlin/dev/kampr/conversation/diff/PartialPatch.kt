package dev.kampr.conversation.diff

import dev.kampr.shared.review.ReviewSide

private val RANGE = Regex("""^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$""")
private const val NO_NEWLINE = "\\ No newline at end of file"

private data class Raw(val sign: Char, val text: String, val number: Int, val unended: Boolean = false)

private class RawHunk(val old: Int, val new: Int, val context: String, val lines: MutableList<Raw> = mutableListOf())

// Some lines of one file's patch, as a patch git takes by itself, or null where they change nothing.
// `held` is the side the tree it goes to already has: the old one, or the new one where the patch is
// applied reversed. A change left out is still in that tree, so there it is context, and it never
// was on the other side.
fun partialPatch(patch: String, held: ReviewSide, wanted: (ReviewSide, Int) -> Boolean): String? {
    val (heading, hunks) = readRaw(patch)
    val out = StringBuilder()
    var shift = 0
    var taken = 0
    for (hunk in hunks) {
        val lines = narrow(hunk.lines, held, wanted)
        val changed = lines.count { it.sign != ' ' }
        if (changed == 0) continue
        taken += changed
        val old = lines.count { it.sign != '+' }
        val new = lines.count { it.sign != '-' }
        val oldAt = if (held == ReviewSide.Old) hunk.old else hunk.new - shift
        val newAt = if (held == ReviewSide.Old) hunk.old + shift else hunk.new
        shift += new - old
        out.append("@@ -${startOf(oldAt, old)},$old +${startOf(newAt, new)},$new @@${hunk.context}\n")
        for (line in lines) {
            out.append(line.sign).append(line.text).append('\n')
            if (line.unended) out.append(NO_NEWLINE).append('\n')
        }
    }
    if (taken == 0) return null
    val whole = taken == hunks.sumOf { hunk -> hunk.lines.count { it.sign != ' ' } }
    val head = (if (whole) heading else changedHeading(heading, held)) ?: return null
    return head.joinToString("\n", postfix = "\n") + out
}

// A side with no lines in it is written as the line before the place.
private fun startOf(first: Int, count: Int) = if (count == 0) first - 1 else first

private fun readRaw(patch: String): Pair<List<String>, List<RawHunk>> {
    val heading = mutableListOf<String>()
    val hunks = mutableListOf<RawHunk>()
    var old = 0
    var new = 0
    var oldLeft = 0
    var newLeft = 0
    for (line in patch.removeSuffix("\n").split('\n')) {
        val inside = oldLeft > 0 || newLeft > 0
        val range = if (inside) null else RANGE.find(line)
        val lines = hunks.lastOrNull()?.lines
        when {
            range != null -> {
                val (from, count, to, became, context) = range.destructured
                oldLeft = count.toIntOrNull() ?: 1
                newLeft = became.toIntOrNull() ?: 1
                old = from.toInt() + if (oldLeft == 0) 1 else 0
                new = to.toInt() + if (newLeft == 0) 1 else 0
                hunks += RawHunk(old, new, context)
            }

            lines == null -> heading += line

            line.startsWith('\\') -> if (lines.isNotEmpty()) lines += lines.removeAt(lines.lastIndex).copy(unended = true)

            inside -> {
                val sign = line.firstOrNull()?.takeIf { it == '-' || it == '+' } ?: ' '
                lines += Raw(sign, line.drop(1), if (sign == '-') old else new)
                if (sign != '+') {
                    old++
                    oldLeft--
                }
                if (sign != '-') {
                    new++
                    newLeft--
                }
            }
        }
    }
    return heading to hunks
}

private fun narrow(lines: List<Raw>, held: ReviewSide, wanted: (ReviewSide, Int) -> Boolean): List<Raw> {
    val has = if (held == ReviewSide.Old) '-' else '+'
    val kept = lines.mapNotNull { line ->
        val side = if (line.sign == '-') ReviewSide.Old else ReviewSide.New
        when {
            line.sign == ' ' || wanted(side, line.number) -> line
            line.sign == has -> line.copy(sign = ' ')
            else -> null
        }
    }
    return kept.flatMapIndexed { at, line ->
        val followed = line.unended && kept.drop(at + 1).any { it.sign != has }
        when {
            !followed || line.sign == has -> listOf(line)

            // It ended the file with no newline, and with something after it now it has one.
            line.sign == ' ' -> listOf(line.copy(sign = '-', unended = has == '-'), line.copy(sign = '+', unended = has == '+'))

            else -> listOf(line.copy(unended = false))
        }
    }
}

// Part of a change is a change to a file that is there on both sides, whether the whole of it made,
// removed or renamed the file.
private fun changedHeading(heading: List<String>, held: ReviewSide): List<String>? {
    val (mark, side) = if (held == ReviewSide.Old) "--- " to "a/" else "+++ " to "b/"
    val name = heading.firstOrNull { it.startsWith(mark) }?.removePrefix(mark) ?: return null
    val quote = if (name.startsWith('"')) "\"" else ""
    val path = name.removePrefix(quote).takeIf { it.startsWith(side) }?.removePrefix(side) ?: return null
    // git ends a name holding a space with a tab on these two lines and nowhere else.
    val plain = path.trimEnd('\t')
    return listOf("diff --git ${quote}a/$plain ${quote}b/$plain", "--- ${quote}a/$path", "+++ ${quote}b/$path")
}
