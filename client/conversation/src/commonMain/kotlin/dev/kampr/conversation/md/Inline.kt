package dev.kampr.conversation.md

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import dev.kampr.shared.model.asPath
import dev.kampr.shared.model.mentionedDirs
import dev.kampr.shared.model.nearer
import dev.kampr.shared.util.safeUrl

data class InlineStyles(val code: SpanStyle, val link: SpanStyle)

// `near` is the directories named earlier in the same reply, nearest first.
fun inlineMarkdown(source: String, styles: InlineStyles, near: List<String> = emptyList()): AnnotatedString = buildAnnotatedString {
    Inline(source, styles, this, near = near).run()
}.markCopies()

private class Inline(
    private val src: String,
    private val styles: InlineStyles,
    private val out: AnnotatedString.Builder,
    // Off inside the label of a written link, which is already a target: scanning it again would
    // stack a second annotation over the same characters and aim it somewhere else.
    private val linkify: Boolean = true,
    var near: List<String> = emptyList(),
) {
    private var at = 0
    private val flanking = Flanking(src)

    private fun pathTarget(path: String): String = pathLink(path, near).also { near = nearer(mentionedDirs(path), near) }

    fun run() {
        val pending = StringBuilder()
        fun flush() {
            if (pending.isNotEmpty()) {
                out.append(pending.toString())
                pending.setLength(0)
            }
        }
        while (at < src.length) {
            val c = src[at]
            when {
                c == '\\' && at + 1 < src.length && !src[at + 1].isLetterOrDigit() -> {
                    pending.append(src[at + 1])
                    at += 2
                }

                c == '`' -> {
                    flush()
                    if (!code()) pending.append(src[at++])
                }

                c == '!' && src.startsWith("![", at) -> {
                    flush()
                    if (!image()) pending.append(src[at++])
                }

                c == '[' -> {
                    flush()
                    if (!link()) pending.append(src[at++])
                }

                c == '<' -> {
                    flush()
                    if (!autolink()) pending.append(src[at++])
                }

                c == '~' && src.startsWith("~~", at) -> {
                    flush()
                    if (!wrap("~~", SpanStyle(textDecoration = TextDecoration.LineThrough))) pending.append(src[at++])
                }

                c == '*' || c == '_' -> {
                    flush()
                    if (!emphasis(c)) pending.append(src[at++])
                }

                c == 'h' || c == 'H' || c == 'm' || c == 'M' -> {
                    val url = if (linkify) urlAt(src, at) else null
                    if (url == null) {
                        if (!path(::flush)) pending.append(src[at++])
                    } else {
                        flush()
                        target(url)
                        at += url.length
                    }
                }

                else -> if (!path(::flush)) pending.append(src[at++])
            }
        }
        flush()
    }

    private fun path(flush: () -> Unit): Boolean {
        if (!linkify) return false
        val (length, path) = pathAt(src, at) ?: return false
        flush()
        marked(src.substring(at, at + length), pathTarget(path))
        at += length
        return true
    }

    private fun code(): Boolean {
        var ticks = 0
        while (at + ticks < src.length && src[at + ticks] == '`') ticks++
        val fence = "`".repeat(ticks)
        val close = src.indexOf(fence, at + ticks)
        if (close < 0) return false
        val body = src.substring(at + ticks, close).trim(' ')
        val start = out.length
        out.withStyle(styles.code) { append(body) }
        if (linkify) {
            val path = asPath(body, bare = false)
            when {
                path != null -> out.addLink(LinkAnnotation.Url(pathTarget(path), TextLinkStyles(styles.link)), start, out.length)
                body.isNotEmpty() -> out.addLink(copyLink(body), start, out.length)
            }
        }
        at = close + ticks
        return true
    }

    // Kampr carries no image bytes, so a picture is named where it stood. Left to the link rule
    // this rendered as a stray `!` beside link-styled alt text, and as nothing but `!` when the
    // alt was empty. The node names a transcript image the same way.
    private fun image(): Boolean {
        val close = matching(at + 1, '[', ']') ?: return false
        if (close + 1 >= src.length || src[close + 1] != '(') return false
        val end = matching(close + 1, '(', ')') ?: return false
        val alt = src.substring(at + 2, close).trim()
        out.append(if (alt.isEmpty()) "[image]" else "[image · $alt]")
        at = end + 1
        return true
    }

    private fun link(): Boolean {
        val close = matching(at, '[', ']') ?: return false
        if (close + 1 >= src.length || src[close + 1] != '(') return false
        val end = matching(close + 1, '(', ')') ?: return false
        val label = src.substring(at + 1, close)
        val written = src.substring(close + 2, end).trim()
        val target = if (written.startsWith('<')) written.drop(1).substringBefore('>') else written.substringBefore(' ')
        val url = safeUrl(target) ?: linkedFile(target, near)
        val start = out.length
        Inline(label, styles, out, linkify = false).run()
        out.addStyle(styles.link, start, out.length)
        if (url != null) {
            out.addLink(LinkAnnotation.Url(url, TextLinkStyles(styles.link)), start, out.length)
        }
        at = end + 1
        return true
    }

    private fun autolink(): Boolean {
        val close = src.indexOf('>', at + 1)
        if (close < 0) return false
        val url = safeUrl(src.substring(at + 1, close)) ?: return false
        target(url)
        at = close + 1
        return true
    }

    private fun target(url: String) = marked(url, url)

    private fun marked(shown: String, url: String) {
        val start = out.length
        out.append(shown)
        out.addStyle(styles.link, start, out.length)
        out.addLink(LinkAnnotation.Url(url, TextLinkStyles(styles.link)), start, out.length)
    }

    private fun emphasis(marker: Char): Boolean {
        if (!flanking.opens(marker, at)) return false
        val double = src.startsWith("$marker$marker", at)
        val token = if (double) "$marker$marker" else "$marker"
        val style = if (double) SpanStyle(fontWeight = FontWeight.Bold) else SpanStyle(fontStyle = FontStyle.Italic)
        return wrap(token, style) { flanking.closes(marker, it) }
    }

    private fun wrap(token: String, style: SpanStyle, closes: (Int) -> Boolean = { true }): Boolean {
        var probe = at + token.length
        while (probe < src.length) {
            if (src[probe] == '\\') {
                probe += 2
                continue
            }
            if (src.startsWith(token, probe) && closes(probe)) break
            probe++
        }
        if (probe >= src.length) return false
        val body = src.substring(at + token.length, probe)
        if (body.isEmpty()) return false
        val start = out.length
        near = Inline(body, styles, out, linkify, near).also { it.run() }.near
        out.addStyle(style, start, out.length)
        at = probe + token.length
        return true
    }

    private fun matching(from: Int, open: Char, close: Char): Int? {
        var depth = 0
        var probe = from
        while (probe < src.length) {
            when {
                src[probe] == '\\' -> probe++

                src[probe] == open -> depth++

                src[probe] == close -> {
                    depth--
                    if (depth == 0) return probe
                }
            }
            probe++
        }
        return null
    }
}
