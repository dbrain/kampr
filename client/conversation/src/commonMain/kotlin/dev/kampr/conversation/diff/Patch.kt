package dev.kampr.conversation.diff

enum class LineKind(val sign: Char) { Added('+'), Removed('-'), Context(' ') }

sealed interface PatchRow {
    // `range` is git's `-3,5 +3,6`, and `context` the function or heading it names after it.
    data class Hunk(val range: String?, val context: String) : PatchRow

    data class Note(val text: String) : PatchRow

    // `old` and `new` are null in a patch whose hunks carry no numbers. `beside` is what the line
    // was before or became, where one run of lines replaced another.
    data class Line(val kind: LineKind, val text: String, val old: Int?, val new: Int?, val beside: String? = null) : PatchRow
}

sealed interface SplitRow {
    data class Whole(val row: PatchRow) : SplitRow
    data class Pair(val left: PatchRow.Line?, val right: PatchRow.Line?) : SplitRow
}

data class DiffCounts(val added: Int, val removed: Int)

private val HUNK = Regex("""^@@ (-(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))?) @@ ?(.*)$""")
private val HEADERS = listOf("diff ", "index ", "similarity index ", "dissimilarity index ", "*** Begin Patch", "*** End Patch", "*** End of File")

// Claude sends a unified diff rebuilt from `structuredPatch`, git its own, and Codex an
// `apply_patch` envelope whose hunks have no numbers and whose files are `***` lines.
fun parsePatch(text: String): List<PatchRow> = Reader(text.split('\n').let { if (it.last().isEmpty()) it.dropLast(1) else it }).read()

private class Reader(private val lines: List<String>) {
    private val rows = mutableListOf<PatchRow>()
    private val removed = mutableListOf<Int>()
    private val added = mutableListOf<Int>()
    private var old: Int? = null
    private var new: Int? = null
    private var oldLeft = 0
    private var newLeft = 0

    fun read(): List<PatchRow> {
        for (at in lines.indices) {
            val line = lines[at]
            val counted = oldLeft > 0 || newLeft > 0
            when {
                counted && isBody(line) -> body(line)
                line.startsWith("@@") -> hunk(line)
                HEADERS.any(line::startsWith) || isFileHeader(at) -> settle()
                line.startsWith("*** ") -> note(line.removePrefix("*** "))
                line.startsWith("\\ No newline") -> Unit
                line.startsWith('\\') -> note(line.drop(1).trim())
                isBody(line) && (line.isNotEmpty() || rows.isNotEmpty()) -> body(line)
                line.isNotEmpty() -> note(line)
            }
        }
        settle()
        return rows
    }

    // Past the lines its header counted, or with no count at all, a removed `-- comment` reads
    // like git's own header, which always comes as a pair.
    private fun isFileHeader(at: Int): Boolean = (lines[at].startsWith("--- ") && lines.getOrNull(at + 1)?.startsWith("+++ ") == true) ||
        (lines[at].startsWith("+++ ") && lines.getOrNull(at - 1)?.startsWith("--- ") == true)

    private fun isBody(line: String) = line.isEmpty() || line[0] == '+' || line[0] == '-' || line[0] == ' '

    private fun hunk(line: String) {
        settle()
        val header = HUNK.find(line)
        if (header == null) {
            old = null
            new = null
            rows += PatchRow.Hunk(null, line.trim('@', ' '))
            return
        }
        val (range, from, count, to, became, context) = header.destructured
        old = from.toIntOrNull()
        new = to.toIntOrNull()
        oldLeft = if (count.isEmpty()) 1 else count.toIntOrNull() ?: 0
        newLeft = if (became.isEmpty()) 1 else became.toIntOrNull() ?: 0
        rows += PatchRow.Hunk(range, context)
    }

    private fun note(text: String) {
        settle()
        old = null
        new = null
        rows += PatchRow.Note(text)
    }

    private fun body(line: String) {
        val text = line.drop(1)
        when (line.firstOrNull()) {
            '-' -> {
                if (added.isNotEmpty()) settle()
                removed += rows.size
                rows += PatchRow.Line(LineKind.Removed, text, old, null)
                old = old?.plus(1)
                oldLeft--
            }

            '+' -> {
                added += rows.size
                rows += PatchRow.Line(LineKind.Added, text, null, new)
                new = new?.plus(1)
                newLeft--
            }

            else -> {
                settle()
                rows += PatchRow.Line(LineKind.Context, text, old, new)
                old = old?.plus(1)
                new = new?.plus(1)
                oldLeft--
                newLeft--
            }
        }
    }

    private fun settle() {
        for ((left, right) in removed.zip(added)) {
            val was = rows[left] as PatchRow.Line
            val became = rows[right] as PatchRow.Line
            rows[left] = was.copy(beside = became.text)
            rows[right] = became.copy(beside = was.text)
        }
        removed.clear()
        added.clear()
    }
}

fun splitRows(rows: List<PatchRow>): List<SplitRow> {
    val out = mutableListOf<SplitRow>()
    val left = mutableListOf<PatchRow.Line>()
    val right = mutableListOf<PatchRow.Line>()
    fun flush() {
        for (i in 0 until maxOf(left.size, right.size)) out += SplitRow.Pair(left.getOrNull(i), right.getOrNull(i))
        left.clear()
        right.clear()
    }
    for (row in rows) {
        when {
            row !is PatchRow.Line -> {
                flush()
                out += SplitRow.Whole(row)
            }

            row.kind == LineKind.Removed -> {
                if (right.isNotEmpty()) flush()
                left += row
            }

            row.kind == LineKind.Added -> right += row

            else -> {
                flush()
                out += SplitRow.Pair(row, row)
            }
        }
    }
    flush()
    return out
}

fun countsOf(rows: List<PatchRow>): DiffCounts {
    var added = 0
    var removed = 0
    for (row in rows) {
        if (row !is PatchRow.Line) continue
        if (row.kind == LineKind.Added) added++
        if (row.kind == LineKind.Removed) removed++
    }
    return DiffCounts(added, removed)
}

fun diffCounts(diff: String): DiffCounts = countsOf(parsePatch(diff))
