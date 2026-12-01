package dev.kampr.terminal

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import dev.kampr.terminal.input.InputSink
import dev.kampr.terminal.input.Latches
import dev.kampr.terminal.input.PaneTextInput
import dev.kampr.terminal.input.focusInput
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertFalse

// Whether anything composed is still waiting on a frame once it has settled. In a browser every
// frame anything awaits is a `requestAnimationFrame` and a full repaint of the scene, so a loop
// that awaits one per turn holds the tab at the display's refresh rate for as long as it is open.
private fun TestScope.asksForFramesAtRest(content: @Composable () -> Unit): Boolean {
    val page = HandDrivenPage(this, content)
    page.settle()
    return page.asksForFrames.also { page.close() }
}

// The report: a Kampr tab held half a core with nothing on it moving. The pane's claim on the
// keyboard was renewed by awaiting a frame every frame, and the keyboard inset had the same shape.
class BrowserIdleTest {
    @Test
    fun aPaneHoldingTheKeyboardAsksForNoFramesAtRest() = runTest {
        val session = PaneSession(BROWSER_PANE)
        val sink = InputSink(BROWSER_PANE, Hush, Latches())
        val asking = asksForFramesAtRest {
            PaneTextInput(session, sink, enabled = true, onChord = {}, modifier = Modifier)
        }
        focusInput(false)
        assertFalse(asking, "a pane holding the keyboard renews its claim every frame")
    }
}
