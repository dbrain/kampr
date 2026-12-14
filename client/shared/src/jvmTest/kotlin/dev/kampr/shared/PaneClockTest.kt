package dev.kampr.shared

import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.ui.rememberPaneClock
import kotlin.test.Test
import kotlin.test.assertTrue

@OptIn(ExperimentalTestApi::class)
class PaneClockTest {
    private class Wall {
        var ms = 0.0
        var reads = 0

        fun read(): Double {
            reads++
            return ms
        }

        fun pass(by: Long) {
            ms += by
        }
    }

    // A transcript's stamps move by the minute, and a pane open on one for an hour has no reason to
    // wake every second for them.
    @Test
    fun aClockReadByTheMinuteWakesByTheMinute() = runComposeUiTest {
        mainClock.autoAdvance = false
        val wall = Wall()
        var seconds by mutableStateOf(false)
        setContent {
            val clock = rememberPaneClock(wall::read)
            BasicText("minute ${clock.minute.toLong()}")
            if (seconds) BasicText("now ${clock.now.toLong()}")
        }
        mainClock.advanceTimeBy(100)
        val before = wall.reads
        repeat(180) {
            wall.pass(1_000)
            mainClock.advanceTimeBy(1_000)
        }
        assertTrue(wall.reads - before <= 4, "a clock nobody read the seconds of was read ${wall.reads - before} times in three minutes")
        onNodeWithText("minute 180000").assertExists()

        seconds = true
        repeat(3) {
            wall.pass(1_000)
            mainClock.advanceTimeBy(1_000)
        }
        onNodeWithText("now 183000").assertExists()

        seconds = false
        mainClock.advanceTimeBy(100)
        val idle = wall.reads
        mainClock.advanceTimeBy(30_000)
        assertTrue(wall.reads - idle <= 1, "the seconds went on ticking after their reader left")
    }
}
