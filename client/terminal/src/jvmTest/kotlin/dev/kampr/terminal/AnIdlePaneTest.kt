package dev.kampr.terminal

import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.LiveTurn
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

// An idle client should do nothing: every repaint of the grid is a whole-surface paint, and a
// browser tab holding one open pays it on a core for as long as it stays open.
@OptIn(ExperimentalTestApi::class)
class AnIdlePaneTest {
    private fun ComposeUiTest.opened(pane: PaneState, reduceMotion: Boolean): PaneSession {
        mainClock.autoAdvance = false
        val session = PaneSession(Phone.PANE)
        phoneTerminal(pane, session, reduceMotion = reduceMotion)
        mainClock.advanceTimeBy(2_000)
        return session
    }

    private fun PaneState.caret(visible: Boolean) = applyPatch(
        ServerMsg.GridPatch(Phone.PANE, listOf(RowDiff(3, listOf(Run(0, "> ")))), Cursor(2, 3, visible), emptyList()),
    )

    // The pane's conversation streams beside its grid on the same state, and a Claude answering
    // sends a live frame per paragraph: each one used to repaint a grid nothing had written to.
    @Test
    fun aConversationFrameDoesNotRepaintTheGrid() = runComposeUiTest {
        val pane = Phone.shell()
        val session = opened(pane, reduceMotion = true)
        val before = session.paints
        pane.applyLive(ServerMsg.ConvoLive(Phone.PANE, LiveTurn("thinking about it")))
        pane.applyState(ServerMsg.ConvoState(Phone.PANE, "running"))
        mainClock.advanceTimeBy(500)
        assertEquals(before, session.paints, "a conversation frame repainted the grid")
        pane.caret(visible = true)
        mainClock.advanceTimeBy(500)
        assertTrue(session.paints > before, "a grid patch has to repaint, or nothing here is measured")
    }

    // Claude hides the terminal's caret and draws its own, so a blink there flips nothing on screen
    // and still repainted the whole grid twice a second.
    @Test
    fun aHiddenCaretDoesNotBlink() {
        for (visible in listOf(true, false)) {
            runComposeUiTest {
                val pane = Phone.shell()
                pane.caret(visible)
                val session = opened(pane, reduceMotion = false)
                val before = session.paints
                mainClock.advanceTimeBy(5_000)
                if (visible) {
                    assertTrue(session.paints > before, "a visible caret has to blink, or nothing here is measured")
                } else {
                    assertEquals(before, session.paints, "a hidden caret repainted the grid")
                }
            }
        }
    }
}
