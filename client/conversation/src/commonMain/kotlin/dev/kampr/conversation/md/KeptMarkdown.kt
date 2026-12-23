package dev.kampr.conversation.md

// What an edit was meant as, with where the caret goes, or null for one that is already what was
// meant: a list and a quote are carried on by a new line, ended by one in an empty item, and taken
// off by a backspace at the front of the words.
fun markdownKept(before: String, after: String, caret: Int): Pair<String, Int>? {
    val rest = after.substring(caret)
    if (!before.endsWith(rest)) return null
    val to = before.length - rest.length
    val from = minOf(before.commonPrefixWith(after).length, caret, to)
    val typed = after.substring(from, caret)
    // A soft keyboard's return can bring the word it was correcting with it, as one edit.
    if (to > from && typed.length > 1 && typed.last() == '\n' && typed.dropLast(1).none(Char::isWhitespace)) {
        val corrected = before.take(from) + typed.dropLast(1)
        return markdownKept(corrected + rest, corrected + "\n" + rest, corrected.length + 1)
    }
    val live = liveMarkdown(before)
    return listKept(live, before, typed, from, to) ?: quoteKept(live, before, typed, from, to)
}

private fun listKept(live: LiveMarkdown, before: String, typed: String, from: Int, to: Int): Pair<String, Int>? {
    val at = live.items.indexOfFirst { from in it.from..it.to }.takeIf { it >= 0 } ?: return null
    val item = live.items[at]
    val empty = before.substring(item.text, item.to).isBlank()
    return when {
        typed.isEmpty() && to == item.text && from == to - 1 -> before.removeRange(item.marker, item.text) to item.marker
        typed != "\n" || from < item.text -> null
        empty && from == to -> ended(live, before, at)
        else -> continued(live, before, at, from, to)
    }
}

private fun continued(live: LiveMarkdown, before: String, at: Int, from: Int, to: Int): Pair<String, Int>? {
    val item = live.items[at]
    val marker = item.next() ?: return null
    val start = before.lastIndexOf('\n', item.from - 1) + 1
    val lead = before.substring(start, item.marker) + marker + " " + if (item.task) "[ ] " else ""
    val head = before.take(from) + "\n" + lead
    return head + renumbered(before, to, item, marker).trimStart(' ') to head.length
}

private fun ended(live: LiveMarkdown, before: String, at: Int): Pair<String, Int> {
    val item = live.items[at]
    val outer = live.items.take(at).lastOrNull { it.indent < item.indent }?.takeIf { oneList(before, it, item) }
    val marker = outer?.next() ?: return before.removeRange(item.from, item.to) to item.from
    val head = before.take(item.from) + " ".repeat(outer.indent) + marker + " " + if (outer.task) "[ ] " else ""
    return head + renumbered(before, item.to, outer, marker) to head.length
}

private fun ListItem.next(): String? {
    if (!bullet[0].isDigit()) return bullet
    return bullet.dropLast(1).toInt().takeIf { it < LAST_NUMBER }?.let { "${it + 1}${bullet.last()}" }
}

// A longer number than this heads no list.
private const val LAST_NUMBER = 999_999_999

private fun oneList(source: String, first: ListItem, second: ListItem): Boolean = source.substring(first.to, second.from).split('\n').drop(1).dropLast(1).none { it.isBlank() }

// What follows `from`, with the numbers a new `marker` runs into moved up by one.
private fun renumbered(source: String, from: Int, beside: ListItem, marker: String): String {
    val rest = source.substring(from)
    if (!marker[0].isDigit()) return rest
    val quoted = beside.from - (source.lastIndexOf('\n', beside.from - 1) + 1)
    var taken = marker.dropLast(1).toInt()
    var over = false
    return rest.split('\n').mapIndexed { index, line ->
        val words = line.drop(quoted)
        val indent = words.length - words.trimStart(' ').length
        val number = NUMBER.find(words)
        val sibling = number != null && indent == beside.indent
        if (index > 0 && !sibling && indent <= beside.indent) over = true
        if (index == 0 || over || !sibling) return@mapIndexed line
        val digits = number.groupValues[1]
        if (digits.toInt() != taken || taken == LAST_NUMBER || number.groupValues[2] != marker.takeLast(1)) {
            over = true
            return@mapIndexed line
        }
        taken++
        line.take(quoted + indent) + taken + words.drop(indent + digits.length)
    }.joinToString("\n")
}

private val NUMBER = Regex("^ *(\\d{1,9})([.)]) ")

// The bar is one thing to whoever is typing. An edit made against the front of the words arrives
// with the hidden marker in its range, so a letter deleted or typed there would take the quote
// with it.
private fun quoteKept(live: LiveMarkdown, before: String, typed: String, from: Int, to: Int): Pair<String, Int>? {
    val rest = before.substring(to)
    val quote = live.quotes.firstOrNull { from in it.from..it.to } ?: live.quotes.firstOrNull { from == it.from - 1 && to in it.from..it.text } ?: return null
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
