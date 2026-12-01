package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import kotlinx.browser.window
import org.w3c.dom.events.Event
import org.w3c.dom.events.KeyboardEvent

private fun apple(): Boolean = js("/Mac|iPhone|iPad/.test(navigator.platform || '')")

actual fun keyPlatform(): KeyPlatform = KeyPlatform(mac = apple(), browser = true)

// The window's capture phase sees every key before whoever has the focus: the terminal's offscreen
// input and Compose's text fields are DOM elements, and Compose hears none of the keys at all while
// nothing in it is focused.
@Composable
internal actual fun Modifier.commandKeys(press: (Chord, repeat: Boolean) -> Boolean): Modifier {
    val latest by rememberUpdatedState(press)
    DisposableEffect(Unit) {
        val platform = keyPlatform()
        val listener: (Event) -> Unit = { event ->
            val chord = chordOf(event as KeyboardEvent, platform)
            if (chord != null && latest(chord, event.repeat)) {
                event.preventDefault()
                event.stopImmediatePropagation()
            }
        }
        window.addEventListener("keydown", listener, true)
        onDispose { window.removeEventListener("keydown", listener, true) }
    }
    return this
}

private fun chordOf(event: KeyboardEvent, platform: KeyPlatform): Chord? {
    if (event.isComposing || event.keyCode == 229) return null
    val key = keyName(event.key, event.code) ?: return null
    return chordOf(key, event.ctrlKey, event.metaKey, event.altKey, event.shiftKey, platform)
}

// What the key prints, so a Dvorak K is K, unless the layout prints no Latin letter there.
private fun keyName(key: String, code: String): String? {
    val printed = key.singleOrNull()?.lowercaseChar()
    return when {
        printed != null && printed in 'a'..'z' -> printed.toString()
        code.startsWith("Key") -> code.removePrefix("Key").lowercase()
        code.startsWith("Digit") -> code.removePrefix("Digit")
        else -> CODES[code] ?: NAMED[key] ?: key.lowercase()
    }
}

private val CODES = mapOf(
    "Comma" to ",", "Period" to ".", "Slash" to "/", "Semicolon" to ";", "Quote" to "'",
    "BracketLeft" to "[", "BracketRight" to "]", "Backslash" to "\\", "Minus" to "-", "Equal" to "=",
    "Backquote" to "`", "Space" to "space",
)

private val NAMED = mapOf(" " to "space", "ArrowUp" to "up", "ArrowDown" to "down", "ArrowLeft" to "left", "ArrowRight" to "right")
