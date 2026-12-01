package dev.kampr.terminal

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performMultiModalInput
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.terminal.view.ZOOM_PER_CLICK
import kotlin.math.floor
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private class ClaudeIo(private val now: () -> Long) : PaneIo {
    var claude = ClaudeWheel()
    override fun send(msg: ClientMsg) {
        if (msg is ClientMsg.InputText) claude.write(now(), msg.text)
    }
    override fun prefs(paneId: String) = PanePrefs()
    override fun info(paneId: String) = PaneInfo(paneId, "node", agent = "claude", cmd = "claude", cols = 94, rows = 60)
}

// What Chrome hands a page for one notch of a mouse wheel, and CMP's web backend passes the DOM's
// `deltaY` through as `scrollDelta` untouched; the conversation's list moves 1 dp for each.
internal const val CHROME_NOTCH = 100f

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.notchIntoHistory() {
    onRoot().performMouseInput {
        moveTo(Offset(width / 2f, height / 2f))
        scroll(-CHROME_NOTCH)
    }
    frames(2)
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.conversationRows(cellHeight: Float): Int = floor(CHROME_NOTCH * density.density / cellHeight).toInt()

// The report, on 0.1.99: "scroll in terminal on desktop wasm ... scrolls much slower than the
// conversation pane". One notch moved the terminal three rows and a Claude pane one report —
// 0.83 of Claude's rows (#527) — where the conversation beside it moved a hundred dp.
@OptIn(ExperimentalTestApi::class)
class BrowserWheelTest {
    @Test
    fun aNotchOverKamprsOwnHistoryMovesAsFarAsTheConversationWould() = runComposeUiTest {
        val session = PaneSession(BROWSER_PANE)
        browserTerminal(shellPane(rows = 200, caretRow = 120), session, DESK)
        val cell = session.grid.cellHeight
        val rows = conversationRows(cell)
        assertTrue(rows > 3, "the notch has to be worth more than the old three rows, or nothing is tested: $rows")

        val before = session.view.scrollY
        notchIntoHistory()
        assertEquals(rows * cell, session.view.scrollY - before, 0.01f, "one notch at a ${cell}px cell")
    }

    private class OverClaude(val io: ClaudeIo, val session: PaneSession)

    private fun ComposeUiTest.overClaude(): OverClaude {
        val io = ClaudeIo { mainClock.currentTime }
        val session = PaneSession(BROWSER_PANE, TestClock { mainClock.currentTime })
        browserTerminal(writtenPane(rows = 60, caretRow = 59), session, DESK, io)
        while (session.view.scrollY < session.view.maxScroll) notchIntoHistory()
        mainClock.advanceTimeBy(1_000)
        io.claude = ClaudeWheel()
        return OverClaude(io, session)
    }

    // Rows and not reports: Claude ramps reports that land together (#567), so a report a row moved
    // it further than the conversation.
    @Test
    fun aNotchOverAClaudePaneMovesItAsManyRowsAsTheConversationWouldMove() = runComposeUiTest {
        val over = overClaude()
        val rows = conversationRows(over.session.grid.cellHeight)
        assertTrue(rows > 3, "the notch has to be worth more than one report, or nothing is tested: $rows")

        notchIntoHistory()
        mainClock.advanceTimeBy(1_000)
        val moved = over.io.claude.rows
        assertTrue(moved in rows..rows + 1, "$rows rows of the conversation's travel and the fraction carried moved Claude $moved")
    }

    // A trackpad in Chrome: a few pixels an event, an event a frame.
    @Test
    fun aTrackpadOverAClaudePaneMovesItAsFarAsTheFingersTravelled() = runComposeUiTest {
        val over = overClaude()
        val perEvent = 24f
        onRoot().performMouseInput { repeat(60) { scroll(-perEvent) } }
        mainClock.advanceTimeBy(1_000)
        val rows = floor(60 * perEvent * density.density / over.session.grid.cellHeight).toInt()
        assertTrue(over.io.claude.rows in rows - 1..rows + 1, "$rows rows of travel moved Claude ${over.io.claude.rows}")
    }

    @Test
    fun aPinchZoomsByHowFarTheFingersSpreadAndANotchByAStep() = runComposeUiTest {
        val session = PaneSession(BROWSER_PANE)
        browserTerminal(shellPane(rows = 60, caretRow = 20), session, DESK)
        fun zoomedBy(events: Int, delta: Float): Float {
            val before = session.view.zoom
            repeat(events) {
                onRoot().performMultiModalInput {
                    key { keyDown(Key.CtrlLeft) }
                    mouse {
                        moveTo(Offset(width / 2f, height / 2f))
                        scroll(delta)
                    }
                    key { keyUp(Key.CtrlLeft) }
                }
                frames(1)
            }
            return session.view.zoom / before
        }
        assertEquals(1.22f, zoomedBy(events = 10, delta = -2f), 0.02f, "a spread of e^0.2")
        assertEquals(0.82f, zoomedBy(events = 10, delta = 2f), 0.02f, "and the same back")
        assertEquals(ZOOM_PER_CLICK, zoomedBy(events = 1, delta = -CHROME_NOTCH), 0.001f, "a mouse's notch is a step")
    }
}
