package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

@OptIn(ExperimentalTestApi::class)
class WorkingSpinnerTest {
    // The turning is the whole of what the ring says, so it turns for a reader who asked for less
    // motion too: a desktop with its animations off (KDE's) is one, and a still ring read as hung.
    @Test
    fun theRingTurnsWhateverTheDeviceAsksOfMotion() {
        for (still in listOf(false, true)) {
            val seen = mutableSetOf<Int>()
            runComposeUiTest {
                mainClock.autoAdvance = false
                setContent {
                    CompositionLocalProvider(LocalReduceMotion provides still, LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone)) {
                        Box(Modifier.testTag("strip")) { WorkingStrip(null, clock = { 0.0 }) }
                    }
                }
                repeat(3) {
                    mainClock.advanceTimeBy(230)
                    seen += onNodeWithTag("strip").captureToImage().toPixelMap().buffer.contentHashCode()
                }
            }
            assertEquals(3, seen.size, "the ring stood still with reduced motion $still")
        }
    }

    // A working agent keeps the ring up for hours, and every frame it asks for repaints the whole
    // scene on the web: at the display's rate that held a browser core at 80% (measured 2026-12-13).
    @Test
    fun theRingTurnsInStepsRatherThanEveryFrame() {
        var changes = 0
        runComposeUiTest {
            mainClock.autoAdvance = false
            setContent {
                CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone)) {
                    Box(Modifier.testTag("strip")) { WorkingStrip(null, clock = { 0.0 }) }
                }
            }
            var last = onNodeWithTag("strip").captureToImage().toPixelMap().buffer.contentHashCode()
            repeat(60) {
                mainClock.advanceTimeByFrame()
                val now = onNodeWithTag("strip").captureToImage().toPixelMap().buffer.contentHashCode()
                if (now != last) changes++
                last = now
            }
        }
        assertTrue(changes in 5..MAX_STEPS_A_SECOND, "the ring changed $changes times in 60 frames")
    }

    private companion object {
        const val MAX_STEPS_A_SECOND = 15
    }
}
