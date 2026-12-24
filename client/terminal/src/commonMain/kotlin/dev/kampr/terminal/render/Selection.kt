package dev.kampr.terminal.render

import dev.kampr.shared.model.BLANK
import dev.kampr.shared.model.Lookup
import dev.kampr.shared.model.TAIL
import dev.kampr.shared.model.appendGlyph
import dev.kampr.shared.model.asPath
import dev.kampr.shared.model.glyphUnits
import dev.kampr.shared.model.lookupFor
import dev.kampr.shared.model.resolvePath
import dev.kampr.shared.net.filePathOf
import dev.kampr.shared.util.safeUrl

data class GridPoint(val row: Int, val col: Int) : Comparable<GridPoint> {
    override fun compareTo(other: GridPoint): Int = if (row != other.row) row - other.row else col - other.col
}

// Linear by default: the selection flows from the first cell to the last across the rows between,
// the way selecting a paragraph does. Block is the secondary mode, for columnar output.
data class Selection(val anchor: GridPoint, val head: GridPoint, val block: Boolean = false) {
    val start: GridPoint get() = if (anchor <= head) anchor else head
    val end: GridPoint get() = if (anchor <= head) head else anchor
    val empty: Boolean get() = anchor == head

    fun span(row: Int, cols: Int): IntRange? {
        val first = start
        val last = end
        if (row < first.row || row > last.row) return null
        if (block) {
            val lo = minOf(first.col, last.col)
            val hi = maxOf(first.col, last.col)
            return lo..hi.coerceAtMost(cols - 1)
        }
        val from = if (row == first.row) first.col else 0
        val to = if (row == last.row) last.col else cols - 1
        if (from > to) return null
        return from..to.coerceAtMost(cols - 1)
    }
}

// A row whose last cell is not blank continued into the next one, so joining them without a
// newline is what reconstructs the logical line. A path or a URL broken by a newline in the middle
// is worse than not copying it at all.
class LogicalText(private val rows: SurfaceRows) {
    private var glyphs = IntArray(0)
    private var styles = IntArray(0)
    private var links = IntArray(0)
    private var marks = emptyArray<String>()

    // The pane is 80x24 until its first grid.reset, so the scratch has to follow the real width
    // rather than the one that happened to be there when the surface was created.
    private fun read(index: Int): Boolean {
        val cols = rows.cols
        if (cols == 0) return false
        if (glyphs.size < cols) {
            glyphs = IntArray(cols)
            styles = IntArray(cols)
            links = IntArray(cols)
            marks = Array(cols) { "" }
        }
        if (!rows.into(index, glyphs, styles, links, marks)) return false
        Placeholders.blankOut(glyphs, marks, cols)
        return true
    }

    private fun wraps(index: Int): Boolean {
        if (!read(index)) return false
        return glyphs[rows.cols - 1] != BLANK
    }

    private fun lastInk(): Int {
        var end = rows.cols - 1
        while (end >= 0 && glyphs[end] == BLANK) end--
        return end
    }

    private fun appendInk(builder: StringBuilder, from: Int, to: Int) {
        for (i in from..to) if (glyphs[i] != TAIL) builder.appendGlyph(glyphs[i]).append(marks[i])
    }

    // What column `col` costs the string appendInk builds: its base in UTF-16 units, plus whatever
    // it is wearing. A column is not a string offset once either can be more than one unit.
    private fun units(col: Int): Int = if (glyphs[col] == TAIL) 0 else glyphUnits(glyphs[col]) + marks[col].length

    // Probe #210: a double-width glyph owns two columns, so the column a finger lands on is not
    // always the column its glyph starts in. Anything turning a column into a character resolves
    // that first, or it is a glyph out. Reads the row already in the scratch.
    private fun lead(col: Int): Int = if (col > 0 && glyphs[col] == TAIL) col - 1 else col

    fun copy(selection: Selection): String {
        val cols = rows.cols
        if (cols == 0) return ""
        val builder = StringBuilder()
        val first = selection.start.row
        val last = selection.end.row
        for (row in first..last) {
            val span = selection.span(row, cols) ?: continue
            if (!read(row)) continue
            val from = lead(span.first)
            var end = span.last
            while (end >= from && glyphs[end] == BLANK) end--
            if (end >= from) appendInk(builder, from, end)
            if (row == last) break
            if (selection.block || !wraps(row)) builder.append('\n')
        }
        return builder.toString()
    }

    // One row's own cells, trailing blanks trimmed. Review walks the grid a row at a time
    // rather than a logical line at a time: a full-screen TUI's rows are what is on the screen,
    // and joining them across a wrap would interleave two columns of a split layout.
    fun rowAt(index: Int): String {
        val cols = rows.cols
        if (cols == 0 || !read(index)) return ""
        val end = lastInk()
        if (end < 0) return ""
        val builder = StringBuilder(end + 1)
        appendInk(builder, 0, end)
        return builder.toString()
    }

    // The logical line through a row, and the offset *in that string* of the column asked for.
    // Column and offset are two different coordinates once a glyph can be two columns wide, and
    // handing a caller the column would put a link detector a character out on every CJK line.
    fun lineAt(index: Int, col: Int): Pair<String, Int> {
        val cols = rows.cols
        if (cols == 0) return "" to 0
        var first = index
        while (first > 0 && wraps(first - 1)) first--
        val builder = StringBuilder()
        var offset = 0
        var row = first
        while (true) {
            if (!read(row)) break
            val end = lastInk()
            if (row == index) {
                val target = lead(col.coerceIn(0, cols - 1))
                var at = builder.length
                for (i in 0 until minOf(target, end + 1)) at += units(i)
                offset = at
            }
            if (end >= 0) appendInk(builder, 0, end)
            if (!wraps(row)) break
            row++
        }
        return builder.toString() to offset
    }

    fun linkAt(index: Int, col: Int): Int {
        if (!read(index) || col !in 0 until rows.cols) return -1
        return links[col]
    }

    // The cells a declared link owns, which is the run around the tapped one carrying its id. By
    // cell rather than by string: an OSC 8 link's label is arbitrary text and its URI is nowhere
    // in the line, so there is no substring to find.
    fun linkSpan(index: Int, col: Int): Selection? {
        val cols = rows.cols
        if (!read(index) || col !in 0 until cols) return null
        val id = links[col]
        var lo = col
        while (lo > 0 && links[lo - 1] == id) lo--
        var hi = col
        while (hi + 1 < cols && links[hi + 1] == id) hi++
        return Selection(GridPoint(index, lo), GridPoint(index, hi))
    }

    // The inverse of `lineAt`'s offset: given a range in the logical line, the cells it was built
    // from. It walks the same rows in the same order and accumulates the same `units`, because a
    // second arithmetic for the same mapping is how the wash comes to sit a glyph off a CJK line.
    // A wrapped line answers with a span across rows, which is what `Selection.span` already draws.
    fun spanOf(index: Int, range: IntRange): Selection? {
        val cols = rows.cols
        if (cols == 0 || range.isEmpty()) return null
        var first = index
        while (first > 0 && wraps(first - 1)) first--
        var start: GridPoint? = null
        var end: GridPoint? = null
        var offset = 0
        var row = first
        while (true) {
            if (!read(row)) break
            val ink = lastInk()
            for (col in 0..ink) {
                val width = units(col)
                if (width == 0) continue
                if (offset < range.last + 1 && offset + width > range.first) {
                    var wide = col
                    while (wide + 1 <= ink && glyphs[wide + 1] == TAIL) wide++
                    if (start == null) start = GridPoint(row, col)
                    end = GridPoint(row, wide)
                }
                offset += width
            }
            if (!wraps(row)) break
            row++
        }
        val head = start ?: return null
        return Selection(head, end ?: head)
    }
}

// Pane output is attacker-influenceable, so detection is a strict scheme match rather than
// "anything with a dot in it", and a hit is only ever offered, never navigated to.
private val URL = Regex("""\b(?:https?|ftp|file)://[^\s"'`<>()\[\]{}]+""")
private val PATH = Regex("""\b[\w.\-/]+\.[A-Za-z][\w]{0,7}:\d+(?::\d+)?\b""")

// Where a shell, a compiler or an agent stops writing a path: whitespace, and the brackets and
// quotes every one of them wraps one in.
private const val BREAKS = "\"'`<>()[]{},;|"

// `main.rs:412:9` is a path and a place in it. The place is the compiler's; the node opens the path.
private val LOCATION = Regex(""":\d+(?::\d+)?$""")

// `File` is a path the route can fetch — absolute, `~/`-rooted, or relative to a pane directory
// that is known. `Path` is the weaker thing beside it: a `file.rs:12` reference a reader can copy
// but nothing can resolve, because without the pane's directory it has nothing to be relative to.
// `Text` is anything else worth copying.
enum class TargetKind { Link, Url, Path, File, Text }

// `range` is the target's own place in the logical line `detectTarget` was handed, and it is what
// lets the grid wash the cells that were hit rather than leaving the operator to guess which of
// forty paths on screen the affordance belongs to. Empty when nothing measured it — a declared
// OSC 8 link is found by cell, not by string, and carries its span separately.
data class Target(val text: String, val kind: TargetKind, val range: IntRange = IntRange.EMPTY, val lookup: Lookup? = null) {
    val opens: Boolean
        get() = when (kind) {
            TargetKind.Path, TargetKind.Text -> false
            TargetKind.File -> true
            TargetKind.Link, TargetKind.Url -> safeUrl(text) != null
        }
}

private fun breaks(c: Char): Boolean = c.isWhitespace() || c in BREAKS

// The token under the finger, with the compiler's location and the sentence's punctuation taken
// off it. An anchored path is taken as `filePathOf` has it; a relative one only by the same rule
// the conversation applies to prose, and only with the pane's directory to resolve it against.
// `range` covers what the grid shows rather than the resolved text, which is longer.
private fun pathAt(line: String, offset: Int, cwd: String?): Target? {
    if (offset !in line.indices || breaks(line[offset])) return null
    var start = offset
    while (start > 0 && !breaks(line[start - 1])) start--
    var end = offset + 1
    while (end < line.length && !breaks(line[end])) end++
    val token = LOCATION.replace(line.substring(start, end).trimEnd('.', ',', ';', ':', '!', '?'), "")
    filePathOf(token.trimEnd('/').ifEmpty { token })?.let { return Target(it, TargetKind.File, start until start + token.length) }
    if (cwd == null) return null
    val relative = asPath(token, bare = true) ?: return null
    return Target(resolvePath(relative, cwd), TargetKind.File, start until start + token.length, lookupFor(relative, cwd))
}

fun detectTarget(line: String, offset: Int, cwd: String? = null): Target? {
    for (match in URL.findAll(line)) {
        if (offset !in match.range) continue
        val text = match.value.trimEnd('.', ',', ';', ':', '!', '?')
        return Target(text, TargetKind.Url, match.range.first until match.range.first + text.length)
    }
    pathAt(line, offset, cwd)?.let { return it }
    for (match in PATH.findAll(line)) {
        if (offset in match.range) return Target(match.value, TargetKind.Path, match.range)
    }
    return null
}
