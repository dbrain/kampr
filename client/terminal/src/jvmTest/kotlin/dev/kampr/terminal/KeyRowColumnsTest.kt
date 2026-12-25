package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.terminal.input.InputSink
import dev.kampr.terminal.input.PaneKeyRow
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertTrue

private const val PANE = "01JNODE/w1:p1"

private object ColumnsIo : PaneIo {
    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String): PanePrefs = PanePrefs()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.keyRow(compact: Boolean) {
    val session = PaneSession(PANE)
    val tokens = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        .let { KamprTokens(SoftTheme, it, typography(it, SoftTheme.label, TypeScale.Phone)) }
    setContent {
        CompositionLocalProvider(LocalTokens provides tokens) {
            Box(Modifier.fillMaxSize()) {
                PaneKeyRow(session, InputSink(PANE, ColumnsIo, session.latches), compact, enabled = true)
            }
        }
    }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.cap(spoken: String): Rect = onNodeWithContentDescription(spoken, substring = true).fetchSemanticsNode().boundsInRoot

@OptIn(ExperimentalTestApi::class)
class KeyRowColumnsTest {
    @Test
    fun theArrowsStayInLineUnderCapsOfOtherWidths() {
        for (compact in listOf(false, true)) {
            runComposeUiTest {
                keyRow(compact)
                val up = cap("Up arrow")
                val down = cap("Down arrow")
                assertTrue(
                    abs(up.left - down.left) < 1f && abs(up.right - down.right) < 1f,
                    "compact=$compact: up spans ${up.left}..${up.right} and down ${down.left}..${down.right}",
                )
            }
        }
    }

    @Test
    fun shiftAndEnterAreTheWideOnes() {
        for (compact in listOf(false, true)) {
            runComposeUiTest {
                keyRow(compact)
                val one = cap("Function").width
                for (name in listOf("Shift", "Enter")) {
                    assertTrue(abs(cap(name).width - one * 1.5f) < 3f, "compact=$compact: $name is ${cap(name).width} beside a $one cap")
                }
            }
        }
    }

    @Test
    fun capsInABlockAreJoinedAndTheArrowsHaveABlockOfTheirOwn() {
        for (compact in listOf(false, true)) {
            runComposeUiTest {
                keyRow(compact)
                val seam = 2 * density.density
                for ((left, right) in listOf("Escape" to "Control", "Shift" to "Function", "Function" to "Enter", "Left arrow" to "Down arrow")) {
                    assertTrue(cap(right).left - cap(left).right <= seam, "compact=$compact: a gap between $left and $right")
                }
                assertTrue(cap("Down arrow").top - cap("Up arrow").bottom <= seam, "compact=$compact: a gap over Down arrow")
                assertTrue(cap("End").left - cap("Enter").right > seam, "compact=$compact: the arrows run into Enter")
            }
        }
    }
}
