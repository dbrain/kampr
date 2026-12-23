package dev.kampr.conversation.md

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import dev.kampr.shared.model.asPath
import dev.kampr.shared.model.mentionedDirs
import dev.kampr.shared.model.nearer

// A path rides a URL annotation under a scheme no browser knows, so every surface that already
// hands its links to `LocalUriHandler` hands paths to the same place, and the conversation's own
// handler is the one thing that has to tell them apart.
private const val PATH_SCHEME = "kampr-path:"

private const val HEADING_SCHEME = "kampr-heading:"

private val SCHEME = Regex("^[A-Za-z][A-Za-z0-9+.-]*:")

private val LINE_SUFFIX = Regex("(:\\d+)+$")

private const val SENTENCE_TAIL = ".,;:!?)'\""

// Neither a path nor `asPath` will hold a control character, so the directories a relative path
// was written beside ride after it under the attachment ids' own separator.
private const val NEAR = '\u001F'

data class PathTap(val path: String, val near: List<String>)

fun pathLink(path: String, near: List<String> = emptyList()): String = (listOf(PATH_SCHEME + path) + near).joinToString(NEAR.toString())

fun tapOfLink(uri: String): PathTap? {
    if (!uri.startsWith(PATH_SCHEME)) return null
    val fields = uri.removePrefix(PATH_SCHEME).split(NEAR)
    val path = fields.first().ifEmpty { return null }
    return PathTap(path, fields.drop(1))
}

fun headingOfLink(uri: String): String? = if (uri.startsWith(HEADING_SCHEME)) uri.removePrefix(HEADING_SCHEME) else null

// What `#the-last-part` names, as the forges that host markdown spell it.
fun headingSlug(text: String): String = text.trim().lowercase().filter { it.isLetterOrDigit() || it == ' ' || it == '-' || it == '_' }.replace(' ', '-')

// The target of a written link that is a file or a section of this one. The brackets around it say it
// is a link, so unlike a path in prose it needs no shape of one: only a scheme makes it something else.
internal fun linkedFile(target: String, near: List<String>): String? {
    val whole = percentDecoded(target)
    if (whole.any { it.code < 0x20 } || whole.startsWith("//")) return null
    val path = whole.substringBefore('#').substringBefore('?').replace(LINE_SUFFIX, "")
    if (SCHEME.containsMatchIn(path)) return null
    if (path.isNotEmpty()) return pathLink(path, near)
    return whole.substringAfter('#', "").ifEmpty { null }?.let { HEADING_SCHEME + it.lowercase() }
}

private fun percentDecoded(text: String): String {
    if ('%' !in text) return text
    val bytes = text.encodeToByteArray()
    val out = ArrayList<Byte>(bytes.size)
    var at = 0
    while (at < bytes.size) {
        val code = if (bytes[at] == '%'.code.toByte() && at + 2 < bytes.size) hexAt(bytes, at + 1) else null
        out += code ?: bytes[at]
        at += if (code == null) 1 else 3
    }
    return out.toByteArray().decodeToString()
}

private fun hexAt(bytes: ByteArray, at: Int): Byte? = bytes.decodeToString(at, at + 2).takeIf { pair -> pair.all { it.isLetterOrDigit() } }?.toIntOrNull(16)?.toByte()

private fun startsWord(src: CharSequence, at: Int): Boolean = at == 0 || src[at - 1].isWhitespace() || src[at - 1] in "([\"'"

// The length of the path starting at `at` and the path itself, or null. The whole whitespace-delimited token is taken and
// then the sentence's own punctuation is given back, so `see ./a.sh.` ends before the full stop.
internal fun pathAt(src: CharSequence, at: Int): Pair<Int, String>? {
    if (!startsWord(src, at)) return null
    val first = src[at]
    if (!(first.isLetterOrDigit() || first == '/' || first == '~' || first == '.' || first == '_')) return null
    var end = at
    while (end < src.length && !src[end].isWhitespace() && src[end] != '`') end++
    while (end > at && src[end - 1] in SENTENCE_TAIL) end--
    if (end <= at) return null
    val token = src.substring(at, end)
    val path = asPath(token, bare = true) ?: return null
    return token.length to path
}

fun AnnotatedString.markPaths(style: SpanStyle, near: List<String> = emptyList()): AnnotatedString {
    val spans = mutableListOf<Triple<Int, Int, String>>()
    val taken = getLinkAnnotations(0, length)
    var at = 0
    while (at < text.length) {
        val found = pathAt(text, at)
        if (found == null || taken.any { at in it.start until it.end }) {
            at++
            continue
        }
        spans += Triple(at, at + found.first, found.second)
        at += found.first
    }
    if (spans.isEmpty()) return this
    var seen = near
    return AnnotatedString.Builder(this).apply {
        for ((start, end, path) in spans) {
            addStyle(style, start, end)
            addLink(LinkAnnotation.Url(pathLink(path, seen), TextLinkStyles(style)), start, end)
            seen = nearer(mentionedDirs(path), seen)
        }
    }.toAnnotatedString()
}
