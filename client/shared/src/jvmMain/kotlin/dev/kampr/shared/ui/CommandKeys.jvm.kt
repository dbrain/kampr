package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type

actual fun keyPlatform(): KeyPlatform = KeyPlatform(mac = System.getProperty("os.name").orEmpty().startsWith("Mac"), browser = false)

@Composable
internal actual fun Modifier.commandKeys(press: (Chord, repeat: Boolean) -> Boolean): Modifier {
    val held = remember { HeldKey() }
    return previewChords(held::repeats, press)
}

// AWT marks no repeat: it is the same key going down twice with nothing let go in between.
private class HeldKey {
    private var down: Key? = null

    fun repeats(event: KeyEvent): Boolean {
        if (event.type != KeyEventType.KeyDown) {
            if (event.key == down) down = null
            return false
        }
        val again = event.key == down
        down = event.key
        return again
    }
}
