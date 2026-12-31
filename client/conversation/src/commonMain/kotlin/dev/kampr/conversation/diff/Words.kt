package dev.kampr.conversation.diff

// The table a word diff needs is one side times the other, and a row is worked out as it scrolls in.
private const val MOST_CELLS = 40_000

// A line sharing less than this of its letters with the other was rewritten rather than edited.
private const val LEAST_SHARED = 0.3

private class Word(val from: Int, val to: Int)

// Which parts of `text` are not in `beside`: none where they are the same, and none where so little
// is shared that marking the parts would mark the line.
fun changedIn(text: String, beside: String): List<IntRange> {
    if (text == beside) return emptyList()
    val mine = wordsOf(text)
    val theirs = wordsOf(beside)
    fun same(a: Int, b: Int): Boolean {
        val x = mine[a]
        val y = theirs[b]
        return x.to - x.from == y.to - y.from && text.regionMatches(x.from, beside, y.from, x.to - x.from)
    }
    var head = 0
    while (head < mine.size && head < theirs.size && same(head, head)) head++
    var tail = 0
    while (tail < mine.size - head && tail < theirs.size - head && same(mine.lastIndex - tail, theirs.lastIndex - tail)) tail++

    val kept = BooleanArray(mine.size) { it < head || it >= mine.size - tail }
    val rows = mine.size - head - tail
    val columns = theirs.size - head - tail
    if (rows > 0 && columns > 0 && rows.toLong() * columns <= MOST_CELLS) {
        val longest = Array(rows + 1) { IntArray(columns + 1) }
        for (a in rows - 1 downTo 0) {
            for (b in columns - 1 downTo 0) {
                longest[a][b] = if (same(head + a, head + b)) longest[a + 1][b + 1] + 1 else maxOf(longest[a + 1][b], longest[a][b + 1])
            }
        }
        var a = 0
        var b = 0
        while (a < rows && b < columns) {
            when {
                same(head + a, head + b) -> {
                    kept[head + a] = true
                    a++
                    b++
                }

                longest[a + 1][b] >= longest[a][b + 1] -> a++

                else -> b++
            }
        }
    }

    fun letters(from: Int, to: Int) = (from until to).count { !text[it].isWhitespace() }
    val shared = mine.indices.sumOf { if (kept[it]) letters(mine[it].from, mine[it].to) else 0 }
    val longer = maxOf(letters(0, text.length), beside.count { !it.isWhitespace() })
    if (shared < longer * LEAST_SHARED) return emptyList()

    val out = mutableListOf<IntRange>()
    for (at in mine.indices) {
        if (kept[at]) continue
        val word = mine[at]
        val last = out.lastOrNull()
        if (last != null && last.last + 1 == word.from) out[out.lastIndex] = last.first until word.to else out += word.from until word.to
    }
    return out
}

private fun wordsOf(text: String): List<Word> {
    val out = mutableListOf<Word>()
    var at = 0
    while (at < text.length) {
        val from = at++
        val c = text[from]
        if (c.isWhitespace()) {
            while (at < text.length && text[at].isWhitespace()) at++
        } else if (c.isLetterOrDigit() || c == '_') {
            while (at < text.length && (text[at].isLetterOrDigit() || text[at] == '_')) at++
        }
        out += Word(from, at)
    }
    return out
}

// Past this a line is not read across but searched for what changed in it: a JSON file on one line.
private const val LONGEST_LINE = 4_000
private const val AROUND = 200

// A line too long to draw, as what changed in it and a little either side. The patch still copies whole.
internal fun focused(text: String, beside: String?): Pair<String, String?> {
    if (text.length <= LONGEST_LINE && (beside == null || beside.length <= LONGEST_LINE)) return text to beside
    if (beside == null) return text.window(0, text.length) to null
    val shorter = minOf(text.length, beside.length)
    var head = 0
    while (head < shorter && text[head] == beside[head]) head++
    var tail = 0
    while (tail < shorter - head && text[text.lastIndex - tail] == beside[beside.lastIndex - tail]) tail++
    val from = (head - AROUND).coerceAtLeast(0)
    val kept = (tail - AROUND).coerceAtLeast(0)
    return text.window(from, text.length - kept) to beside.window(from, beside.length - kept)
}

private fun String.window(from: Int, to: Int): String {
    val end = minOf(to, from + LONGEST_LINE)
    val before = if (from > 0) "… " else ""
    val after = if (end < length) " … ${length - end} more characters" else ""
    return before + substring(from, end) + after
}
