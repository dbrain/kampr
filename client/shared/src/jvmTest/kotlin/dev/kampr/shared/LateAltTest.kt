package dev.kampr.shared

import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.KeyInjectionScope
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.ui.LateAlt
import kotlin.test.Test
import kotlin.test.assertEquals

@OptIn(ExperimentalTestApi::class)
class LateAltTest {
    private class Clock(var at: Long = 10_000)

    private class Case(val what: String, val meant: Boolean, val keys: KeyInjectionScope.(Clock) -> Unit)

    private val cases = listOf(
        Case("alt let go as the return goes down", true) {
            keyDown(Key.AltLeft)
            keyUp(Key.AltLeft)
            it.at += 60
            pressKey(Key.Enter)
        },
        Case("the other alt, and the keypad's return", true) {
            keyDown(Key.AltRight)
            keyUp(Key.AltRight)
            it.at += 240
            pressKey(Key.NumPadEnter)
        },
        Case("alt let go a while before", false) {
            keyDown(Key.AltLeft)
            keyUp(Key.AltLeft)
            it.at += 260
            pressKey(Key.Enter)
        },
        Case("alt that typed something", false) {
            keyDown(Key.AltLeft)
            pressKey(Key.Q)
            keyUp(Key.AltLeft)
            it.at += 20
            pressKey(Key.Enter)
        },
        Case("a second return", false) {
            keyDown(Key.AltLeft)
            keyUp(Key.AltLeft)
            pressKey(Key.Enter)
            pressKey(Key.Enter)
        },
        Case("alt held", true) {
            keyDown(Key.AltLeft)
            it.at += 9_000
            pressKey(Key.Enter)
            keyUp(Key.AltLeft)
        },
        Case("no alt at all", false) { pressKey(Key.Enter) },
    )

    @Test
    fun aReturnIsAltsWhereAltWasOnlyJustLetGo() {
        for (case in cases) {
            runComposeUiTest {
                val clock = Clock()
                val late = LateAlt { clock.at }
                var last: Boolean? = null
                setContent {
                    Box(
                        Modifier.size(20.dp).testTag("keys").onPreviewKeyEvent { event ->
                            val meant = late.meant(event)
                            val returned = event.key == Key.Enter || event.key == Key.NumPadEnter
                            if (returned && event.type == KeyEventType.KeyDown) last = meant
                            false
                        }.focusable(),
                    )
                }
                onNodeWithTag("keys").requestFocus()
                onNodeWithTag("keys").performKeyInput { case.keys(this, clock) }
                waitForIdle()
                assertEquals(case.meant, last, case.what)
            }
        }
    }
}
