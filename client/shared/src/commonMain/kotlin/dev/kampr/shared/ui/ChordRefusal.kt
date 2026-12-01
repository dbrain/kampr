package dev.kampr.shared.ui

// Why a chord may not carry a command, or null where it may. A chord is taken from whatever has the
// keyboard, so anything a program in a terminal, the reply box or the browser needs is not offered:
// `Escapes.kt` sends every ctrl+letter and every alt key to the program, and `ReplyKeys.kt` edits
// with them. ctrl+K is the exception the palette has always been, and ctrl+shift+K is its kill-line.
fun chordRefusal(chord: Chord, platform: KeyPlatform): String? {
    val said = chord.label(platform)
    return when {
        browserKeeps(chord, platform) -> "The browser keeps $said for itself and never gives it to a page."
        chord.key.isFunctionKey -> null
        chord.alt -> "$said goes to the program in a terminal."
        !chord.mod && !chord.ctrl -> "$said is typing. Hold ${if (platform.mac) "Cmd" else "Ctrl"} with it, or use a function key."
        chord.mod && chord.ctrl -> "macOS keeps the Ctrl+Cmd keys."
        chord.key in EDITING_KEYS -> "$said is for editing text and driving programs."
        macKeeps(chord, platform) -> "macOS keeps $said."
        chord.shift -> shiftedRefusal(chord, said)
        platform.mac && chord.mod -> "$said is for editing text.".takeIf { chord.key in MAC_TEXT_KEYS }
        reachesTerminal(chord) -> "$said goes to the program in a terminal."
        else -> null
    }
}

private fun shiftedRefusal(chord: Chord, said: String): String? = when (chord.key) {
    "c", "v" -> "$said copies or pastes in a terminal."
    "k" -> "$said clears to the end of the line."
    "z" -> "$said redoes an edit."
    "-" -> "$said goes to the program in a terminal."
    else -> null
}

private val String.isFunctionKey: Boolean get() = length > 1 && startsWith('f') && drop(1).all(Char::isDigit)

private val EDITING_KEYS = setOf("enter", "tab", "escape", "backspace", "delete", "insert", "up", "down", "left", "right", "home", "end", "pageup", "pagedown")

private val MAC_TEXT_KEYS = setOf("a", "c", "v", "x", "z")

private fun reachesTerminal(chord: Chord): Boolean {
    if (chord.mod && chord.key == "k") return false
    return chord.key == "space" || (chord.key.length == 1 && (chord.key[0] in 'a'..'z' || chord.key[0] in "[]\\-"))
}

private val BROWSER_PLAIN = setOf("n", "t", "w", "q", "tab", "pageup", "pagedown", "0", "-", "=", "f4") + ('1'..'9').map(Char::toString)
private val BROWSER_SHIFTED = setOf("n", "t", "w", "p", "q", "tab")

private fun browserKeeps(chord: Chord, platform: KeyPlatform): Boolean = platform.browser &&
    when {
        chord.key == "f11" -> true
        chord.key == "f4" && chord.alt -> true
        chord.mod && chord.shift -> chord.key in BROWSER_SHIFTED || (platform.mac && chord.key in setOf("[", "]"))
        chord.mod -> chord.key in BROWSER_PLAIN || (platform.mac && chord.key in setOf("l", "r", "h", "m", ","))
        else -> false
    }

private fun macKeeps(chord: Chord, platform: KeyPlatform): Boolean = platform.mac &&
    chord.mod &&
    if (chord.shift) chord.key in setOf("q", "3", "4", "5", "/") else chord.key in setOf("q", "w", "h", "m", "space", "`", ",")
