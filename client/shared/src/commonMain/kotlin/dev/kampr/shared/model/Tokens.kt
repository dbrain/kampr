package dev.kampr.shared.model

// What a press on a line of output means to take. `crates/kampr-tui/src/token.rs` is this in Rust,
// and `crates/kampr-tui/tests/fixtures/tokens.txt` holds the two to one answer.

data class Token(val range: IntRange, val text: String)

// `steps` nest, narrowest first, and `best` is the one a press takes. `offers` is false for a word
// of a sentence, which nobody taps to copy: a long press or a double click still takes it.
data class Tokens(val steps: List<Token>, val best: Int, val offers: Boolean)

private const val BORDERS = "│┃║"
private const val OPENERS = "\"'`([{<,;|"
private const val CLOSERS = "\"'`)]}>,;:.!?|"
private const val JOINERS = "_.@+~%/:-"
private const val URL_ENDS = "\"'`<>()[]{}$BORDERS"
private const val PROMPTS = "$%#>❯»λ✗"
private const val PROSE = 4
private const val SHORT_NUMBER = 3
private val MODIFIERS = setOf("ctrl", "control", "shift", "alt", "opt", "option", "cmd", "command", "super", "meta")

fun tokensAt(line: String, at: Int): Tokens? {
    if (at !in line.indices || line[at].isWhitespace() || line[at] in BORDERS) return null
    val cell = cellAt(line, at)
    val run = runAt(line, at)
    val core = coreAt(line, at)
    val url = urlAt(line, at)
    val path = run.takeIf { bracketedPath(line.substring(it)) }
    val best = url ?: path ?: core ?: run
    val inside = core ?: run
    val part = if (url == null && line[at] != ':') around(line, at, inside) { it != ':' } else inside
    val quoted = quotedAt(line, at)
    val steps = ArrayDeque(listOf(best))
    val others = listOfNotNull(
        around(line, at, inside) { it.isLetterOrDigit() || it == '_' },
        around(line, at, part) { it != '/' },
        part,
        core,
        run,
        quoted,
        commandAt(line, cell),
        cell,
    ).filter { at in it }.sortedBy { it.last - it.first }
    for (next in others) if (steps.last() inside next) steps.addLast(next)
    for (next in others.asReversed()) if (next inside steps.first()) steps.addFirst(next)
    return Tokens(steps.map { Token(it, line.substring(it)) }, steps.indexOf(best), url != null || best == quoted || worthTaking(line, best))
}

private infix fun IntRange.inside(other: IntRange): Boolean = this != other && first >= other.first && last <= other.last

private inline fun around(line: String, at: Int, within: IntRange, holds: (Char) -> Boolean): IntRange {
    if (!holds(line[at])) return IntRange.EMPTY
    var from = at
    while (from > within.first && holds(line[from - 1])) from--
    var to = at
    while (to < within.last && holds(line[to + 1])) to++
    return from..to
}

private fun trimmed(line: String, range: IntRange): IntRange {
    var (from, to) = range.first to range.last
    while (from <= to && line[from].isWhitespace()) from++
    while (to >= from && line[to].isWhitespace()) to--
    return from..to
}

// A panel's row between the borders either side of the press.
private fun cellAt(line: String, at: Int): IntRange = trimmed(line, around(line, at, line.indices) { it !in BORDERS })

private fun runAt(line: String, at: Int): IntRange {
    var (from, to) = around(line, at, line.indices) { !it.isWhitespace() && it !in BORDERS }.let { it.first to it.last }
    while (from < at && line[from] in OPENERS) from++
    while (to > at && line[to] in CLOSERS && !closes(line, from, to)) to--
    return from..to
}

// Whether the bracket at `to` closes one inside the run, as `main()` and `[slug]` do.
private fun closes(line: String, from: Int, to: Int): Boolean {
    val open = when (line[to]) {
        ')' -> '('
        ']' -> '['
        '}' -> '{'
        else -> return false
    }
    return (from..to).count { line[it] == open } >= (from..to).count { line[it] == line[to] }
}

// An address, a path with its line, a hash, an image and its tag: letters, digits and what joins them.
private fun coreAt(line: String, at: Int): IntRange? {
    fun joins(c: Char) = c.isLetterOrDigit() || c in JOINERS
    if (!joins(line[at])) return null
    var (from, to) = around(line, at, line.indices, ::joins).let { it.first to it.last }
    while (to >= from && line[to] in ".:-") to--
    if (from <= to && line[from] == ':' && !line.startsWith("::", from)) from++
    return (from..to).takeIf { at in it && it.any { i -> line[i].isLetterOrDigit() } }
}

private fun urlAt(line: String, at: Int): IntRange? {
    var colon = line.indexOf("://")
    while (colon >= 0) {
        var from = colon
        while (from > 0 && (line[from - 1].isLetterOrDigit() || line[from - 1] in "+-")) from--
        var to = colon + 2
        while (to + 1 < line.length && !line[to + 1].isWhitespace() && line[to + 1] !in URL_ENDS) to++
        while (line[to] in ".,;:!?") to--
        if (from < colon && to > colon + 2 && at in from..to) return from..to
        colon = line.indexOf("://", colon + 3)
    }
    return null
}

private fun bracketedPath(run: String): Boolean = '/' in run && run.any { it in "[(" } &&
    run.all { it.isLetterOrDigit() || it in JOINERS || it in "[]()$" }

private fun quotedAt(line: String, at: Int): IntRange? {
    for (quote in "\"'`") {
        var open = -1
        for (i in line.indices) {
            if (line[i] != quote) continue
            when {
                open >= 0 -> {
                    if (at in open + 1 until i) return open + 1 until i
                    open = -1
                }

                // An apostrophe is not an opening quote.
                i == 0 || !line[i - 1].isLetterOrDigit() -> open = i
            }
        }
    }
    return null
}

private fun commandAt(line: String, cell: IntRange): IntRange? {
    for (i in cell.first until cell.last) {
        if (line[i] !in PROMPTS || line[i + 1] != ' ') continue
        val before = if (i == cell.first) null else line[i - 1]
        val prompt = when {
            before == null -> true
            before.isWhitespace() -> line[i] !in "#>%"
            else -> !before.isDigit()
        }
        if (prompt) return trimmed(line, i + 1..cell.last)
    }
    return null
}

private fun worthTaking(line: String, best: IntRange): Boolean {
    val text = line.substring(best)
    if (text.all { it.isDigit() }) return text.length >= SHORT_NUMBER
    if (text.none { it.isLetterOrDigit() } || chord(text)) return false
    return !plain(text) || proseAround(line, best) < PROSE
}

// `shift+tab` in a program's hints is a key to press, not text to keep.
private fun chord(text: String): Boolean {
    val keys = text.split('+')
    return keys.size > 1 && keys.first().lowercase() in MODIFIERS && keys.none { it.isEmpty() }
}

private fun plain(word: String): Boolean = word.isNotEmpty() && word.first().isLetter() && word.last().isLetter() && word.all { it.isLetter() || it in "'’-" }

// How many plain words stand in a row here with one space between them. A listing's columns stand further apart.
private fun proseAround(line: String, best: IntRange): Int {
    val words = line.split(' ')
    val here = line.substring(0, best.first).count { it == ' ' }
    fun word(i: Int) = words.getOrNull(i)?.trim { it in "$OPENERS$CLOSERS" }?.let(::plain) == true
    var from = here
    while (word(from - 1)) from--
    var to = here
    while (word(to + 1)) to++
    return to - from + 1
}
