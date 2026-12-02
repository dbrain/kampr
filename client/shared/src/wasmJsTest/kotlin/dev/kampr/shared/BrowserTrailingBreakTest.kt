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
import androidx.compose.ui.window.ComposeViewport
import dev.kampr.shared.platform.keepTrailingBreaks
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.TestResult
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlin.test.Test
import kotlin.test.assertEquals

private fun stage(): org.w3c.dom.Element = js(
    "(function () { var d = document.createElement('div'); d.id = 'break-stage'; document.body.appendChild(d); return d; })()",
)

private fun strike() {
    js("(function () { var d = document.getElementById('break-stage'); if (d) d.remove(); })()")
}

private fun focusWindow() {
    js("window.focus()")
}

// The browser is made to edit, since where it edits is what is in question and no DOM call tells
// the place in advance: a selection set past the last line break reads back as it was set.
private fun input(type: String, data: String?) {
    js(
        """
        (function () {
            var a = document.activeElement;
            while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
            var before = a.textContent.length;
            document.execCommand(data ? 'insertText' : 'delete', false, data);
            var at = getSelection().getComposedRanges({ shadowRoots: [a.getRootNode()] })[0];
            var change = a.textContent.length - before;
            a.dispatchEvent(new InputEvent('beforeinput', {
                inputType: type, data: data, bubbles: true, composed: true,
                targetRanges: [new StaticRange({
                    startContainer: at.startContainer, startOffset: at.startOffset - Math.max(change, 0),
                    endContainer: at.startContainer, endOffset: at.startOffset + Math.max(-change, 0)
                })]
            }));
        })()
        """,
    )
}

private fun deleteForward() {
    js("document.execCommand('forwardDelete')")
}

private suspend fun pause(ms: Long) = withContext(Dispatchers.Default) { delay(ms) }

private var up by mutableStateOf(false)

class BrowserTrailingBreakTest {
    private fun field(text: String, act: suspend (TextFieldState) -> Unit): TestResult = runTest {
        val state = TextFieldState(text)
        focusWindow()
        keepTrailingBreaks()
        up = true
        ComposeViewport(stage()) {
            if (up) {
                val ask = remember { FocusRequester() }
                LaunchedEffect(Unit) { ask.requestFocus() }
                BasicTextField(state = state, modifier = Modifier.focusRequester(ask))
            }
        }
        pause(300)
        try {
            act(state)
        } finally {
            up = false
            pause(100)
            strike()
        }
    }

    private suspend fun typed(state: TextFieldState, type: String, data: String? = null): String {
        input(type, data)
        pause(150)
        return state.text.toString()
    }

    @Test
    fun wordsTypedAfterALineBreakLandOnTheNewLine() = field("hello") { state ->
        state.edit { append("\n") }
        pause(150)
        assertEquals("hello\nt", typed(state, "insertText", "t"))
        assertEquals("hello\ntw", typed(state, "insertText", "w"))
    }

    @Test
    fun backspaceAfterALineBreakTakesTheBreak() = field("hello") { state ->
        state.edit { append("\n\n") }
        pause(150)
        assertEquals("hello\n", typed(state, "deleteContentBackward"))
        assertEquals("hello", typed(state, "deleteContentBackward"))
    }

    @Test
    fun aFieldThatOpensOnATrailingBreakIsTypedIntoBelowIt() = field("hello\n") { state ->
        assertEquals("hello\nt", typed(state, "insertText", "t"))
    }

    @Test
    fun aDeleteWithNothingAfterItLeavesTheNewLineToTypeOn() = field("hello\n") { state ->
        deleteForward()
        assertEquals("hello\nt", typed(state, "insertText", "t"))
    }
}
