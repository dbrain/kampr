package dev.kampr.shared.model

private const val TAG_LENGTH = 32
private const val TAGS_PER_PANE = 16

// docs/30 §4: lowercase letters, digits, `-`, `_` and `.`, at most 32 characters.
fun tagOf(word: String): String? = word.trim().removePrefix("#").lowercase()
    .filter { it in 'a'..'z' || it in '0'..'9' || it == '-' || it == '_' || it == '.' }
    .take(TAG_LENGTH)
    .ifEmpty { null }

// What a person typed into the tag field, as the node will keep it: split on spaces and commas,
// each word made a tag, repeats dropped, at most sixteen.
fun tagsOf(text: String): List<String> = text.split(' ', ',', '\n', '\t').mapNotNull(::tagOf).distinct().take(TAGS_PER_PANE)
