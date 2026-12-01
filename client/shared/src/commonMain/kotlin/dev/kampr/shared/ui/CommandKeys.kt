package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type

// Every key pressed anywhere in the app, before whatever has the focus; `press` is told whether it is
// a held key coming round again, and answers whether it took it.
@Composable
internal expect fun Modifier.commandKeys(press: (Chord, repeat: Boolean) -> Boolean): Modifier

internal fun Modifier.previewChords(repeats: (KeyEvent) -> Boolean, press: (Chord, repeat: Boolean) -> Boolean): Modifier {
    val platform = keyPlatform()
    return onPreviewKeyEvent { event ->
        val repeat = repeats(event)
        event.type == KeyEventType.KeyDown && chordOf(event, platform)?.let { press(it, repeat) } == true
    }
}
