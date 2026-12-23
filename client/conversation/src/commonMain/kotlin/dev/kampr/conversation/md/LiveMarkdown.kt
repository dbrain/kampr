package dev.kampr.conversation.md

enum class Ink { Bold, Italic, Strike, Code, Heading, Marker }

data class Inked(val from: Int, val to: Int, val ink: Ink)

// One line of a quote: `from` is where the line starts and `text` where its words do, past the
// `> ` a reader is shown as a bar.
data class QuotedLine(val from: Int, val text: Int, val to: Int)

// A reply's markdown while it is being written, as places in the words as typed. Nothing is taken
// out of them here: the box's words are also the pane's own line.
class LiveMarkdown(val inks: List<Inked>, val quotes: List<QuotedLine>, val bullets: List<Int>)

// Past this a paste is not being read as it is typed, and every keystroke would scan it again.
private const val MOST_READ = 20_000

private val QUOTE = Regex("^(> )+")
private val FENCE = Regex("^ {0,3}(`{3,}|~{3,}).*$")
private val HEADING = Regex("^#{1,6} +\\S")
private val BULLET = Regex("^ *([-*+]) ")

fun liveMarkdown(source: String): LiveMarkdown {
    val inks = mutableListOf<Inked>()
    val quotes = mutableListOf<QuotedLine>()
    val bullets = mutableListOf<Int>()
    if (source.length > MOST_READ) return LiveMarkdown(inks, quotes, bullets)
    var fence: String? = null
    var from = 0
    for (line in source.split('\n')) {
        val to = from + line.length
        val mark = FENCE.matchEntire(line)?.groupValues?.get(1)
        val open = fence
        when {
            open != null -> {
                inks += Inked(from, to, Ink.Code)
                if (mark != null && line.trim() == mark && mark.startsWith(open)) fence = null
            }

            mark != null -> {
                inks += Inked(from, to, Ink.Code)
                fence = mark
            }

            else -> {
                val quoted = QUOTE.find(line)?.value?.length ?: 0
                if (quoted > 0) quotes += QuotedLine(from, from + quoted, to)
                val text = line.substring(quoted)
                val at = from + quoted
                val bullet = BULLET.find(text)
                if (HEADING.containsMatchIn(text)) {
                    inks += Inked(at, to, Ink.Heading)
                    inks += Inked(at, at + text.indexOf(' '), Ink.Marker)
                }
                bullet?.let { bullets += at + it.groups[1]!!.range.first }
                val skip = bullet?.value?.length ?: 0
                Scan(text.substring(skip), at + skip, inks).run()
            }
        }
        from = to + 1
    }
    return LiveMarkdown(inks.filter { it.to > it.from }, quotes, bullets)
}

private class Scan(private val src: String, private val base: Int, private val out: MutableList<Inked>) {
    private val flanking = Flanking(src)

    fun run(from: Int = 0, to: Int = src.length) {
        var at = from
        while (at < to) {
            val c = src[at]
            at = when {
                c == '\\' -> at + 2
                c == '`' -> code(at, to)
                c == '~' && src.startsWith("~~", at) -> span(at, to, "~~", Ink.Strike) { true }
                (c == '*' || c == '_') && flanking.opens(c, at) -> emphasis(at, to, c)
                c == '*' || c == '_' -> past(at, to, c)
                else -> at + 1
            }
        }
    }

    private fun past(at: Int, to: Int, c: Char): Int {
        var end = at
        while (end < to && src[end] == c) end++
        return end
    }

    private fun code(at: Int, to: Int): Int {
        val body = past(at, to, '`')
        val ticks = src.substring(at, body)
        val close = src.indexOf(ticks, body)
        if (close < 0 || close + ticks.length > to) return body
        val end = close + ticks.length
        out += Inked(base + at, base + end, Ink.Code)
        marks(at, body, close, end)
        return end
    }

    private fun emphasis(at: Int, to: Int, marker: Char): Int {
        val double = src.startsWith("$marker$marker", at)
        val token = if (double) "$marker$marker" else "$marker"
        return span(at, to, token, if (double) Ink.Bold else Ink.Italic) { flanking.closes(marker, it) }
    }

    private fun span(at: Int, to: Int, token: String, ink: Ink, closes: (Int) -> Boolean): Int {
        val body = at + token.length
        var close = body
        while (close + token.length <= to && !(src.startsWith(token, close) && closes(close))) close += if (src[close] == '\\') 2 else 1
        if (close == body || close + token.length > to) return body
        val end = close + token.length
        out += Inked(base + body, base + close, ink)
        marks(at, body, close, end)
        run(body, close)
        return end
    }

    private fun marks(at: Int, body: Int, close: Int, end: Int) {
        out += Inked(base + at, base + body, Ink.Marker)
        out += Inked(base + close, base + end, Ink.Marker)
    }
}

// What an edit beside a quote's hidden `> ` was meant as, with where the caret goes, or null for
// one that is already what was meant. The bar is one thing to whoever is typing: a backspace at the
// front of the line takes it whole, words typed there go inside it, a new line carries it on, and a
// new line in an empty one ends it. An edit made against the front of the words arrives with the
// hidden marker in its range, so a letter deleted or typed there would take the quote with it.
fun quoteKept(before: String, after: String, caret: Int): Pair<String, Int>? {
    val rest = after.substring(caret)
    if (!before.endsWith(rest)) return null
    val to = before.length - rest.length
    val from = minOf(before.commonPrefixWith(after).length, caret, to)
    val typed = after.substring(from, caret)
    val quotes = liveMarkdown(before).quotes
    val quote = quotes.firstOrNull { from in it.from..it.to } ?: quotes.firstOrNull { from == it.from - 1 && to in it.from..it.text } ?: return null
    val bar = before.substring(quote.from, quote.text)
    val within = to <= quote.text
    return when {
        typed == "\n" && quote.text == quote.to -> before.removeRange(quote.from, quote.to) to quote.from
        typed == "\n" && from >= quote.text -> before.take(from) + "\n" + bar + rest to from + 1 + bar.length
        typed == "\n" && within -> before.take(quote.from) + "\n" + before.substring(quote.from) to quote.from + 1
        from >= quote.text -> null
        typed.isEmpty() && within && to > from -> before.removeRange(quote.from, quote.text) to quote.from
        typed.isEmpty() && oneLetter(before.substring(quote.text, maxOf(to, quote.text))) -> before.removeRange(quote.text, to) to quote.text
        typed.isNotEmpty() && within -> before.take(quote.text) + typed + before.substring(quote.text) to quote.text + typed.length
        else -> null
    }
}

private fun oneLetter(text: String) = text.length == 1 || (text.length == 2 && text[0].isHighSurrogate())
