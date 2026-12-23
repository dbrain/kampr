package dev.kampr.conversation.md

// CommonMark 6.2, and the reason the whole run is measured rather than the one character under
// the cursor: a delimiter is emphasis only where a word begins or ends. `_` is stricter than
// `*` by design, because identifiers are made of it — `SC_4.00bpw_H5` and
// `kampr_core::pane_registry` are words with underscores in them, not italics.
internal class Flanking(private val src: String) {
    fun opens(marker: Char, start: Int): Boolean {
        val (left, right) = sides(start, runOf(marker, start))
        if (marker != '_') return left
        val before = src.getOrNull(start - 1)
        return left && (!right || (before != null && punctuation(before)))
    }

    fun closes(marker: Char, start: Int): Boolean {
        val run = runOf(marker, start)
        val (left, right) = sides(start, run)
        if (marker != '_') return right
        val after = src.getOrNull(start + run)
        return right && (!left || (after != null && punctuation(after)))
    }

    private fun runOf(marker: Char, from: Int): Int {
        var run = 0
        while (from + run < src.length && src[from + run] == marker) run++
        return run
    }

    private fun sides(start: Int, run: Int): Pair<Boolean, Boolean> {
        val before = src.getOrNull(start - 1)
        val after = src.getOrNull(start + run)
        val left = after != null && !after.isWhitespace() &&
            (!punctuation(after) || before == null || before.isWhitespace() || punctuation(before))
        val right = before != null && !before.isWhitespace() &&
            (!punctuation(before) || after == null || after.isWhitespace() || punctuation(after))
        return left to right
    }

    private fun punctuation(c: Char) = !c.isLetterOrDigit() && !c.isWhitespace()
}
