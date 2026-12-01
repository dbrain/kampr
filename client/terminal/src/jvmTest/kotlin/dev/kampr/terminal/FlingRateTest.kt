package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.Density
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.LocalPaneChrome
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneChrome
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.terminal.view.TerminalView
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertTrue

// A fling is a distance and a time, and neither is the display's to choose: counted by frames, a
// 120 Hz phone coasted at twice the speed for half as long.
class FlingRateTest {
    private class Coast(val travel: Float, val ms: Long, val half: Float)

    private fun coast(hz: Int): Coast {
        val pane = Phone.shell(rows = 8, caretRow = 3)
        pane.applyScrollback(
            ServerMsg.Scrollback(Phone.PANE, 0, (0 until 400).map { RowDiff(it, listOf(Run(0, "history $it"))) }, 400, complete = true, capped = false),
        )
        val session = PaneSession(Phone.PANE)
        val scene = ImageComposeScene(411, 914, Density(1f)) {
            CompositionLocalProvider(
                LocalReduceMotion provides false,
                LocalTokens provides Phone.tokens(),
                LocalPaneIo provides HushIo,
                LocalSafeArea provides Phone.BARS,
                LocalPaneChrome provides PaneChrome(Phone.HEADER),
            ) { Box(Modifier.fillMaxSize()) { TerminalView(pane, session, HushIo) } }
        }
        try {
            val frame = 1_000_000_000L / hz
            var now = 0L
            val step = {
                now += frame
                scene.render(now).close()
            }
            repeat(40) { step() }
            val start = session.view.scrollY
            session.view.fling(Offset(200f, 400f), Offset(0f, 3000f))
            Snapshot.sendApplyNotifications()
            val began = now
            var half = 0f
            while (abs(session.view.velocityY) > 1f && now - began < 5_000_000_000L) {
                step()
                if (half == 0f && now - began >= 250_000_000L) half = session.view.scrollY - start
            }
            return Coast(session.view.scrollY - start, (now - began) / 1_000_000, half)
        } finally {
            scene.close()
        }
    }

    @Test
    fun aFlingGoesAsFarAndAsLongAtAnyFrameRate() {
        val slow = coast(60)
        assertTrue(slow.travel > 300f, "the fling went nowhere: ${slow.travel}")
        for (hz in listOf(120, 30)) {
            val other = coast(hz)
            assertTrue(abs(other.travel - slow.travel) < slow.travel * 0.1f, "${slow.travel} px at 60 Hz, ${other.travel} at $hz")
            assertTrue(abs(other.ms - slow.ms) <= 120, "${slow.ms} ms at 60 Hz, ${other.ms} at $hz")
            assertTrue(abs(other.half - slow.half) < slow.half * 0.15f, "${slow.half} px in 250 ms at 60 Hz, ${other.half} at $hz")
        }
    }
}
