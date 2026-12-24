package dev.kampr.conversation.md

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import dev.kampr.shared.model.tokensAt

// Text a tap copies rides a URL annotation for the same reason a path does (`Paths.kt`). It is drawn
// as it was: nothing opens, so nothing should look as though it would.
private const val COPY_SCHEME = "kampr-copy:"

private const val SHORTEST = 7

fun copyLink(text: String): LinkAnnotation.Url = LinkAnnotation.Url(COPY_SCHEME + text)

fun textToCopy(uri: String): String? = if (uri.startsWith(COPY_SCHEME)) uri.removePrefix(COPY_SCHEME) else null

// Addresses, hashes, ids and versions. A code span is a name whatever is in it, but in prose only
// something with a digit in it and no reading as a word is worth taking a tap for.
fun AnnotatedString.markCopies(): AnnotatedString {
    val taken = getLinkAnnotations(0, length)
    val spans = mutableListOf<IntRange>()
    var at = 0
    while (at < text.length) {
        if (text[at].isWhitespace()) {
            at++
            continue
        }
        var end = at
        while (end < text.length && !text[end].isWhitespace()) end++
        copyIn(at, end)?.takeIf { span -> taken.none { it.start <= span.last && it.end > span.first } }?.let { spans += it }
        at = end
    }
    if (spans.isEmpty()) return this
    return AnnotatedString.Builder(this).apply {
        for (span in spans) addLink(copyLink(text.substring(span)), span.first, span.last + 1)
    }.toAnnotatedString()
}

private fun AnnotatedString.copyIn(from: Int, end: Int): IntRange? {
    if (end - from < SHORTEST) return null
    val run = text.substring(from, end)
    val digit = run.indexOfFirst { it.isDigit() }
    if (digit < 0) return null
    val best = tokensAt(run, digit)?.let { it.steps[it.best] } ?: return null
    if (best.text.length < SHORTEST || best.text.all { it.isDigit() }) return null
    return best.range.first + from..best.range.last + from
}
