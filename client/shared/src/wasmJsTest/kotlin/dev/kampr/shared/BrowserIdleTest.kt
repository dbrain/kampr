package dev.kampr.shared

import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.ui.imeInset
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse

// A keyboard 300 px tall, the way a phone browser reports one: the layout viewport keeps its
// height and the visual viewport loses it.
private fun raiseKeyboard(px: Int) {
    js(
        """
        (function () {
            if (!globalThis.__kamprRealInnerHeight) {
                globalThis.__kamprRealInnerHeight = Object.getOwnPropertyDescriptor(window, 'innerHeight');
            }
            Object.defineProperty(window, 'innerHeight', { value: window.visualViewport.height + px, configurable: true });
            window.visualViewport.dispatchEvent(new Event('resize'));
        })()
        """,
    )
}

private fun lowerKeyboard() {
    js(
        """
        (function () {
            var real = globalThis.__kamprRealInnerHeight;
            if (!real) return;
            Object.defineProperty(window, 'innerHeight', real);
            globalThis.__kamprRealInnerHeight = null;
            window.visualViewport.dispatchEvent(new Event('resize'));
        })()
        """,
    )
}

// The report: a Kampr tab held half a core with nothing on it moving. In a browser every frame
// anything awaits is a `requestAnimationFrame` and a repaint of the whole scene, and the keyboard
// inset awaited one every frame just to read a number that moves only when a keyboard does.
class BrowserIdleTest {
    @Test
    fun theKeyboardInsetAsksForNoFramesAndStillFollowsTheKeyboard() = runTest {
        var inset: Dp = (-1).dp
        val page = HandDrivenPage(this) { inset = imeInset() }
        try {
            page.settle()
            assertFalse(page.asksForFrames, "the keyboard inset polls the browser every frame")
            raiseKeyboard(300)
            page.settle()
            assertEquals(300.dp, inset, "the inset never noticed the keyboard come up")
            lowerKeyboard()
            page.settle()
            assertEquals(0.dp, inset, "the inset never noticed the keyboard go away")
        } finally {
            lowerKeyboard()
            page.close()
        }
    }

    @Test
    fun anAppThatLeavesAfterTheNextCameStillLeavesItTheKeyboard() = runTest {
        var apps by mutableStateOf(listOf("old"))
        val insets = mutableMapOf<String, Dp>()
        val page = HandDrivenPage(this) {
            for (app in apps) key(app) { insets[app] = imeInset() }
        }
        try {
            for (on in listOf(listOf("old"), listOf("old", "new"), listOf("new"))) {
                apps = on
                page.settle()
            }
            raiseKeyboard(300)
            page.settle()
            assertEquals(300.dp, insets["new"])
        } finally {
            lowerKeyboard()
            page.close()
        }
    }
}
