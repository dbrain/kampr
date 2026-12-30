package dev.kampr.shared.util

// Pane output and agent output can both carry fetched web content, so a URL is data, not an
// instruction: only schemes that can do nothing but navigate become live links, and anything else
// stays inert text.
private val SAFE_SCHEME = Regex("^(https?|mailto):", RegexOption.IGNORE_CASE)

fun httpsUrl(raw: String): String? = safeUrl(raw)?.takeIf { it.startsWith("https://", ignoreCase = true) }

fun safeUrl(raw: String): String? {
    val url = raw.trim()
    if (url.isEmpty() || url.any { it.isWhitespace() || it.code < 0x20 }) return null
    return url.takeIf { SAFE_SCHEME.containsMatchIn(it) }
}
