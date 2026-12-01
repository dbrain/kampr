package dev.kampr.terminal

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PaneModes
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.terminal.input.RING_OPENS_MS
import dev.kampr.terminal.input.RING_REPORT_MS
import dev.kampr.terminal.view.WHEEL_ROWS
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

// Short enough to fit the desk, so the program's whole screen is on show and no travel is Kampr's.
private const val GRID_ROWS = 30
private const val RING = 200

private class ProgramIo(
    private val agent: String?,
    cmd: String?,
    private val modes: PaneModes?,
    private val now: () -> Long = { 0L },
    held: Int = RING,
) : PaneIo {
    var held by mutableIntStateOf(held)
    var running by mutableStateOf(cmd)
    val typed = mutableListOf<String>()
    val claude = ClaudeWheel()
    override fun send(msg: ClientMsg) {
        if (msg !is ClientMsg.InputText) return
        typed += msg.text
        claude.write(now(), msg.text)
    }
    override fun prefs(paneId: String) = PanePrefs()
    override fun info(paneId: String) = PaneInfo(paneId, "node", agent = agent, cmd = running, cols = 94, rows = GRID_ROWS, modes = modes, scrollbackRows = held)
}

private fun ring(fromTop: Int = 0, rows: Int = RING) = ServerMsg.Scrollback(
    pane = Phone.PANE,
    fromTop = fromTop,
    rows = (fromTop until fromTop + rows).map { RowDiff(it, listOf(Run(0, "shell era $it"))) },
    totalRows = rows,
    complete = true,
    capped = false,
)

// The shell session from before the program started, still held: neither herdr (which never labels
// muffit) nor a native node (whose harness list does not name it) supersedes it, so the ring sits
// above a program that owns every row of the grid.
private fun screenOverARing(): PaneState = Phone.filled(rows = GRID_ROWS, caretRow = GRID_ROWS - 1).also { it.applyScrollback(ring()) }

// What muffit-tui sets at startup, measured off a pty: `?1049h ?1000h ?1002h ?1003h ?1015h ?1006h`.
private val MUFFIT_MODES = PaneModes(mouse = "any", mouseSgr = true, altScreen = true)

private class Case(val label: String, val agent: String?, val cmd: String?, val modes: PaneModes?, val sent: String, val held: Int = RING)

private val TAKERS = listOf(
    Case("muffit in a herdr pane, which reports no modes", "muffit", "muffit", null, "\u001b[<64;"),
    Case("muffit's TUI in a herdr pane, which labels it nothing (#699)", null, "muffit-tui", null, "\u001b[<64;"),
    Case("muffit in a native session, with its measured modes", "muffit", "muffit", MUFFIT_MODES, "\u001b[<64;"),
    Case("a program on the main screen that took the mouse", null, "htop", PaneModes(mouse = "any", mouseSgr = true), "\u001b[<64;"),
    Case("a pager on the alternate screen with alternate scroll", null, "less", PaneModes(altScroll = true, altScreen = true), "\u001bOA"),
    Case("less in a herdr pane, which hides the ring under it (#244)", null, "less", null, "\u001bOA", held = 0),
    Case("vim in a herdr pane, which hides the ring under it (#293)", null, "vim", null, "\u001bOA", held = 0),
)

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.wheelUp(notches: Int) {
    repeat(notches) {
        onRoot().performMouseInput {
            moveTo(Offset(width / 2f, height / 2f))
            scroll(-1f)
        }
        waitForIdle()
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.dragDown() {
    onRoot().performTouchInput {
        var y = 100f
        down(Offset(width / 2f, y))
        repeat(10) {
            y += 150f
            moveTo(Offset(width / 2f, y))
        }
        up()
    }
    waitForIdle()
}

private fun reportRow(report: String): Int = report.substringAfterLast(';').dropLast(1).toInt()

// The report, on 0.1.153 in a desktop browser: *"now that it actually scrolls, scrolling back isn't
// scrolling the TUI, it's taking me above the TUI rendering"*. muffit's TUI holds the alternate
// screen and asked for the mouse, so the wheel is its, as it is in every terminal (docs/26, rule 1).
// The ring above it is a shell nobody is looking at, and it was what the wheel moved.
@OptIn(ExperimentalTestApi::class)
class AProgramHoldingTheScreenOverARingTest {
    @Test
    fun aWheelOverAProgramThatTookItScrollsTheProgramAndNotTheRing() = runComposeUiTest {
        for (case in TAKERS) {
            val io = ProgramIo(case.agent, case.cmd, case.modes, held = case.held)
            val pane = screenOverARing()
            val session = PaneSession(Phone.PANE)
            deskTerminal(pane, session, io)
            waitForIdle()
            assertEquals(RING, pane.scrollback.historyRows, "${case.label}: the ring has to be held, or nothing is tested")
            val before = session.view.scrollY

            wheelUp(6)
            assertEquals(before, session.view.scrollY, 0.01f, "${case.label}: the wheel scrolled Kampr's ring")
            assertTrue(io.typed.isNotEmpty(), "${case.label}: the program was sent nothing")
            assertTrue(io.typed.all { it.startsWith(case.sent) }, "${case.label}: ${io.typed.first().drop(1)}")
            if (case.sent.startsWith("\u001b[<")) {
                assertTrue(
                    io.typed.all { reportRow(it) in 1..GRID_ROWS },
                    "${case.label}: a report named a row of the ring, not of the program's screen: ${io.typed.first().drop(1)}",
                )
            }
        }
    }

    // A build has the pane's foreground and not its screen, and a prompt has nothing to hear a key.
    @Test
    fun aWheelOverAJobOnTheMainScreenScrollsTheRing() = runComposeUiTest {
        for ((cmd, held) in listOf("cargo" to RING, null to 0)) {
            val io = ProgramIo(null, cmd, null, held = held)
            val session = PaneSession(Phone.PANE)
            deskTerminal(screenOverARing(), session, io)
            waitForIdle()
            val before = session.view.scrollY
            wheelUp(2)
            assertTrue(session.view.scrollY > before, "$cmd: the ring stayed put")
            assertTrue(io.typed.isEmpty(), "$cmd: was sent ${io.typed}")
        }
    }

    // The count is as old as the node's last sweep, and the ring fills live.
    @Test
    fun aZeroTheRingHasOutgrownIsTheRingsUntilItIsCountedAgain() = runComposeUiTest {
        val io = ProgramIo(null, "cargo", null, held = 0)
        val pane = Phone.filled(rows = GRID_ROWS, caretRow = GRID_ROWS - 1)
        val session = PaneSession(Phone.PANE)
        deskTerminal(pane, session, io)
        fun pass(ms: Long) {
            mainClock.advanceTimeBy(ms)
            waitForIdle()
        }
        fun fill(from: Int) {
            runOnIdle { pane.applyScrollback(ring(from, 100)) }
            waitForIdle()
        }
        pass(RING_OPENS_MS + 100)
        fill(0)
        wheelUp(2)
        assertEquals(emptyList(), io.typed, "a fresh pane filling under a build")

        io.held = 100
        pass(100)
        io.held = 0
        io.running = "less"
        pass(100)
        wheelUp(1)
        assertTrue(io.typed.isNotEmpty() && io.typed.all { it.startsWith("\u001bOA") }, "a pager over rows that were counted: ${io.typed}")

        io.typed.clear()
        io.running = "cargo"
        fill(100)
        wheelUp(1)
        assertEquals(emptyList(), io.typed, "cleared, and filling again")

        io.running = "less"
        pass(RING_REPORT_MS + 100)
        wheelUp(1)
        assertTrue(io.typed.isNotEmpty(), "a pager opened before a sweep saw the rows")
    }

    @Test
    fun aFingerOverMuffitScrollsMuffitAndNotTheRing() = runComposeUiTest {
        val io = ProgramIo("muffit", "muffit", MUFFIT_MODES)
        val session = PaneSession(Phone.PANE)
        phoneTerminal(screenOverARing(), session, io = io)
        waitForIdle()
        val top = (session.view.maxScroll - RING * session.grid.cellHeight).coerceAtLeast(0f)

        dragDown()
        assertTrue(session.view.scrollY <= top + 0.01f, "the drag went into the ring: ${session.view.scrollY} past $top")
        assertTrue(io.typed.isNotEmpty(), "the drag never reached muffit")
        assertTrue(io.typed.all { reportRow(it) in 1..GRID_ROWS }, "a report named a row of the ring: ${io.typed.first().drop(1)}")
    }

    // A harness the node does supersede leaves the travel of the ring it took away (`reserved`, so
    // the surface does not jump when the rows come back). Nothing is drawn there, and a wheel spent
    // its way up through that blank before the first notch reached the program.
    @Test
    fun aWheelOverAHarnessIsNotSpentOnTheRoomLeftForASupersededRing() = runComposeUiTest {
        val now = { mainClock.currentTime }
        val io = ProgramIo("claude", "claude", null, now)
        val pane = screenOverARing()
        val session = PaneSession(Phone.PANE, TestClock(now))
        deskTerminal(pane, session, io)
        waitForIdle()
        pane.applyScrollback(ServerMsg.Scrollback(Phone.PANE, fromTop = RING, rows = emptyList(), totalRows = 0, complete = true, capped = false))
        waitForIdle()
        assertEquals(0, pane.scrollback.historyRows, "the ring has to be superseded, or nothing is tested")
        val before = session.view.scrollY

        wheelUp(3)
        assertEquals(before, session.view.scrollY, 0.01f, "the wheel travelled into the blank left for the ring")
        mainClock.advanceTimeBy(2_000)
        assertEquals(3 * WHEEL_ROWS.toInt(), io.claude.rows, "every row of every notch: ${io.typed}")
    }
}
