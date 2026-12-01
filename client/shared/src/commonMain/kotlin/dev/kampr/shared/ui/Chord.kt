package dev.kampr.shared.ui

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key

data class KeyPlatform(val mac: Boolean, val browser: Boolean)

expect fun keyPlatform(): KeyPlatform

// `mod` is ⌘ on a Mac and ctrl everywhere else, so one default reads right on both. `ctrl` is the
// Mac's own control key and nothing elsewhere.
data class Chord(val key: String, val mod: Boolean = false, val ctrl: Boolean = false, val alt: Boolean = false, val shift: Boolean = false) {
    fun encode(): String = listOfNotNull("mod".takeIf { mod }, "ctrl".takeIf { ctrl }, "alt".takeIf { alt }, "shift".takeIf { shift }, key).joinToString("+")

    // Words rather than ⌘ ⌥ ⇧: the interface face has none of those and the browser has no fallback.
    fun label(platform: KeyPlatform): String = listOfNotNull(
        "Ctrl".takeIf { ctrl || (mod && !platform.mac) },
        "Cmd".takeIf { mod && platform.mac },
        (if (platform.mac) "Option" else "Alt").takeIf { alt },
        "Shift".takeIf { shift },
        keyLabel(key),
    ).joinToString("+")
}

fun parseChord(text: String): Chord? {
    val parts = text.trim().lowercase().split('+')
    val key = parts.last()
    val held = parts.dropLast(1)
    if (key !in KEY_NAMES || held.toSet().size != held.size || !MODIFIERS.containsAll(held)) return null
    return Chord(key, mod = "mod" in held, ctrl = "ctrl" in held, alt = "alt" in held, shift = "shift" in held)
}

private val MODIFIERS = setOf("mod", "ctrl", "alt", "shift")

// Null for a Super chord off a Mac: that key is the window manager's.
fun chordOf(key: String, ctrl: Boolean, meta: Boolean, alt: Boolean, shift: Boolean, platform: KeyPlatform): Chord? = when {
    key !in KEY_NAMES -> null
    platform.mac -> Chord(key, mod = meta, ctrl = ctrl, alt = alt, shift = shift)
    meta -> null
    else -> Chord(key, mod = ctrl, alt = alt, shift = shift)
}

fun chordOf(event: KeyEvent, platform: KeyPlatform): Chord? = COMPOSE_KEYS[event.key]?.let {
    chordOf(it, event.isCtrlPressed, event.isMetaPressed, event.isAltPressed, event.isShiftPressed, platform)
}

private val LETTERS = ('a'..'z').map(Char::toString)

private val LETTER_KEYS = listOf(
    Key.A, Key.B, Key.C, Key.D, Key.E, Key.F, Key.G, Key.H, Key.I, Key.J, Key.K, Key.L, Key.M,
    Key.N, Key.O, Key.P, Key.Q, Key.R, Key.S, Key.T, Key.U, Key.V, Key.W, Key.X, Key.Y, Key.Z,
)

private val DIGIT_KEYS = listOf(Key.Zero, Key.One, Key.Two, Key.Three, Key.Four, Key.Five, Key.Six, Key.Seven, Key.Eight, Key.Nine)

private val FUNCTION_KEYS = listOf(Key.F1, Key.F2, Key.F3, Key.F4, Key.F5, Key.F6, Key.F7, Key.F8, Key.F9, Key.F10, Key.F11, Key.F12)

private val COMPOSE_KEYS: Map<Key, String> = LETTER_KEYS.zip(LETTERS).toMap() +
    DIGIT_KEYS.mapIndexed { n, key -> key to "$n" } +
    FUNCTION_KEYS.mapIndexed { n, key -> key to "f${n + 1}" } +
    mapOf(
        Key.Comma to ",", Key.Period to ".", Key.Slash to "/", Key.Semicolon to ";", Key.Apostrophe to "'",
        Key.LeftBracket to "[", Key.RightBracket to "]", Key.Backslash to "\\", Key.Minus to "-", Key.Equals to "=",
        Key.Grave to "`", Key.Spacebar to "space", Key.Enter to "enter", Key.NumPadEnter to "enter", Key.Tab to "tab",
        Key.Escape to "escape", Key.Backspace to "backspace", Key.Delete to "delete", Key.Insert to "insert",
        Key.DirectionUp to "up", Key.DirectionDown to "down", Key.DirectionLeft to "left", Key.DirectionRight to "right",
        Key.MoveHome to "home", Key.MoveEnd to "end", Key.PageUp to "pageup", Key.PageDown to "pagedown",
    )

private val KEY_NAMES: Set<String> = COMPOSE_KEYS.values.toSet()

private val KEY_LABELS = mapOf("up" to "↑", "down" to "↓", "left" to "←", "right" to "→", "pageup" to "PageUp", "pagedown" to "PageDown")

private fun keyLabel(key: String): String = KEY_LABELS[key] ?: key.replaceFirstChar(Char::uppercase)
