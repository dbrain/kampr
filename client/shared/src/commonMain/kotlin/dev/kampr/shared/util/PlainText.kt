package dev.kampr.shared.util

private val WHITESPACE = Regex("\\s+")

// Somebody else's words on one line, without the characters that move or hide the ones around them.
fun plainText(raw: String): String = raw
    .map { if (it.isWhitespace()) ' ' else it }
    .filterNot(::unseen)
    .joinToString("")
    .replace(WHITESPACE, " ")
    .trim()
