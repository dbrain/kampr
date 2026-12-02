package dev.kampr.shared

import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.window.ComposeViewport
import dev.kampr.shared.ui.LateAlt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlin.test.Test
import kotlin.test.assertEquals

private fun stage(): org.w3c.dom.Element = js(
    "(function () { var d = document.createElement('div'); d.id = 'alt-stage'; document.body.appendChild(d); return d; })()",
)

private fun strike() {
    js("(function () { var d = document.getElementById('alt-stage'); if (d) d.remove(); })()")
}

private fun press(type: String, key: String, code: String) {
    js(
        """
        (function () {
            var a = document.activeElement;
            while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
            if (a) a.dispatchEvent(new KeyboardEvent(type, { key: key, code: code, bubbles: true, cancelable: true }));
        })()
        """,
    )
}

// A text field takes no keys while its window has no focus, and a headless page starts without it.
private fun focusWindow() {
    js("window.focus()")
}

private suspend fun pause(ms: Long) = withContext(Dispatchers.Default) { delay(ms) }

private var up by mutableStateOf(false)

// What a text field in a real browser is told of an alt pressed by itself.
class BrowserLateAltTest {
    @Test
    fun anAltLetGoJustBeforeTheReturnIsHeardThroughTheBrowser() = runTest {
        val heard = mutableListOf<Boolean>()
        focusWindow()
        up = true
        ComposeViewport(stage()) {
            if (up) {
                val ask = remember { FocusRequester() }
                val late = remember { LateAlt() }
                val field = remember { TextFieldState() }
                LaunchedEffect(Unit) { ask.requestFocus() }
                BasicTextField(
                    state = field,
                    modifier = Modifier.focusRequester(ask).onPreviewKeyEvent {
                        val meant = late.meant(it)
                        if (it.key == Key.Enter && it.type == KeyEventType.KeyDown) heard += meant
                        false
                    },
                )
            }
        }
        pause(300)
        for ((key, code) in listOf("Alt" to "AltLeft", "Alt" to "AltRight", "AltGraph" to "AltRight")) {
            press("keydown", key, code)
            press("keyup", key, code)
            press("keydown", "Enter", "Enter")
            press("keyup", "Enter", "Enter")
            pause(300)
        }
        press("keydown", "Enter", "Enter")
        pause(50)
        up = false
        pause(100)
        strike()
        assertEquals(listOf(true, true, true, false), heard)
    }
}
