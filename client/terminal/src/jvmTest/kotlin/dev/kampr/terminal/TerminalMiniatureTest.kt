package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onNodeWithTag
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
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.terminal.view.TerminalMiniature
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals

private fun row(at: Int, text: String) = RowDiff(at, listOf(Run(0, text)))

@OptIn(ExperimentalTestApi::class)
class TerminalMiniatureTest {
    private val pane = PaneState("n/p", StyleTable())

    private fun patch(at: Int, text: String) = pane.applyPatch(ServerMsg.GridPatch("n/p", listOf(row(at, text)), Cursor(0, at, true), emptyList()))

    private fun ComposeUiTest.picture(): Int = onNodeWithTag("mini").captureToImage().toPixelMap().buffer.contentHashCode()

    // Four panes of a busy tab are four programs repainting: a picture of one is redrawn a couple of
    // times a second and not with each of its frames, caret included.
    @Test
    fun aBusyPaneIsRedrawnOnABeat() = runComposeUiTest {
        mainClock.autoAdvance = false
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        setContent {
            CompositionLocalProvider(LocalTokens provides KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Phone))) {
                Box(Modifier.size(200.dp, 120.dp).testTag("mini")) { TerminalMiniature(pane) }
            }
        }
        mainClock.advanceTimeBy(100)
        val empty = picture()
        pane.applyReset(ServerMsg.GridReset("n/p", 40, 12, listOf(row(0, "cargo test")), Cursor(0, 1, true), emptyList()))
        mainClock.advanceTimeBy(64)
        val first = picture()
        assertNotEquals(empty, first, "the first grid is drawn as it lands")
        for (at in 2..6) {
            patch(at, "line $at of the output")
            mainClock.advanceTimeBy(48)
            assertEquals(first, picture(), "frame $at waits for the beat")
        }
        mainClock.advanceTimeBy(400)
        assertNotEquals(first, picture(), "and the beat draws what there is")
    }
}
