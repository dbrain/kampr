package dev.kampr.shared.util

private val WHITESPACE = Regex("\\s+")

// What the tag characters begin with, which spell words nobody sees and are two `Char`s each, so
// `unseen` cannot tell.
private const val TAG = '\uDB40'

private fun untagged(raw: String): String = if (TAG !in raw) raw else raw.filterIndexed { at, c -> c != TAG && raw.getOrNull(at - 1) != TAG }

// Somebody else's words on one line, without the characters that move or hide the ones around them.
fun plainText(raw: String): String = untagged(raw)
    .map { if (it.isWhitespace()) ' ' else it }
    .filterNot(::unseen)
    .joinToString("")
    .replace(WHITESPACE, " ")
    .trim()

// The same with its lines kept.
fun plainLines(raw: String): List<String> = untagged(raw).replace("\r\n", "\n").replace('\r', '\n').trim('\n').split('\n')
    .map { line -> line.replace('\t', ' ').filterNot(::unseen).trimEnd() }
