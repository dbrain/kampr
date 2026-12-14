package dev.kampr.conversation

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ComposerMirror
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.SafeArea
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.time.AbstractLongTimeSource
import kotlin.time.DurationUnit

private class CountedClock : AbstractLongTimeSource(DurationUnit.MILLISECONDS) {
    var reads = 0

    override fun read(): Long {
        reads++
        return 0
    }
}

@OptIn(ExperimentalTestApi::class)
class IdleComposerTest {
    // Every conversation on screen holds a reply box, and the box mirrors the pane's own: with
    // nothing waiting on the pane's quiet it has nothing to look at, so it does not wake to look.
    @Test
    fun aReplyBoxWithNothingWaitingNeverWakes() = runComposeUiTest {
        mainClock.autoAdvance = false
        val clock = CountedClock()
        val mirror = ComposerMirror(clock)
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
                LocalSafeArea provides SafeArea(top = 0.dp, bottom = 0.dp),
            ) {
                Composer("claude", enabled = true, onSend = {}, mirror = mirror)
            }
        }
        mainClock.advanceTimeBy(1_000)
        val before = clock.reads
        mainClock.advanceTimeBy(10_000)
        assertEquals(before, clock.reads, "an idle reply box woke to settle a line nobody was waiting on")
    }
}
