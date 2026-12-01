package dev.kampr.terminal

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.ScrollWheel
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.click
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PaneModes
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import kotlin.math.roundToInt
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val TICK = 16L

private class ScrollIo(val store: KamprStore, private val now: () -> Long) : PaneIo {
    class Sent(val at: Long, val text: String)

    val sent = mutableListOf<Sent>()
    override fun send(msg: ClientMsg) {
        if (msg is ClientMsg.InputText) sent += Sent(now(), msg.text)
    }
    override fun prefs(paneId: String) = PanePrefs()
    override fun info(paneId: String) = store.paneInfo(paneId)

    fun claudeRows(from: Int = 0): Int = ClaudeWheel().also { claude -> sent.drop(from).forEach { claude.write(it.at, it.text) } }.rows
    fun keysSent(from: Int = 0): Int = sent.drop(from).sumOf { Regex("\u001bO[AB]").findAll(it.text).count() }
}

private fun herd(agent: String?, cmd: String?, modes: PaneModes? = null) = ServerMsg.Herd(
    nodes = emptyList(),
    panes = listOf(PaneInfo(Phone.PANE, "node", agent = agent, cmd = cmd, cols = 94, rows = 40, modes = modes)),
)

@OptIn(ExperimentalTestApi::class)
private class ScrollRig(val test: ComposeUiTest, val io: ScrollIo, val session: PaneSession) {
    val view get() = session.view
    val cell get() = session.grid.cellHeight

    fun herdSays(agent: String?, cmd: String?, modes: PaneModes? = null) {
        io.store.accept(herd(agent, cmd, modes))
        pass(100)
    }

    fun pass(ms: Long) = test.mainClock.advanceTimeBy(ms)

    fun wheel(notches: Float, axis: ScrollWheel = ScrollWheel.Vertical) {
        test.onRoot().performMouseInput {
            moveTo(Offset(width / 2f, height / 2f))
            scroll(notches, axis)
        }
    }

    fun spendTheSurface(left: Float = 0f) = test.runOnIdle {
        view.scrollBy(0f, 10_000f)
        view.scrollBy(0f, -left)
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.rigged(
    pane: PaneState = Phone.shell(rows = 8, caretRow = 3),
    agent: String? = "claude",
    cmd: String? = agent,
    modes: PaneModes? = null,
): ScrollRig {
    val now = { mainClock.currentTime }
    val io = ScrollIo(KamprStore().also { it.accept(herd(agent, cmd, modes)) }, now)
    val session = PaneSession(Phone.PANE, TestClock(now))
    phoneTerminal(pane, session, io = io, reduceMotion = false)
    mainClock.autoAdvance = false
    return ScrollRig(this, io, session)
}

private fun ringed(): PaneState = Phone.shell(rows = 8, caretRow = 3).also {
    it.applyScrollback(
        ServerMsg.Scrollback(
            pane = Phone.PANE,
            fromTop = 0,
            rows = (0 until 400).map { row -> RowDiff(row, listOf(Run(0, "history $row"))) },
            totalRows = 400,
            complete = true,
            capped = false,
        ),
    )
}

@OptIn(ExperimentalTestApi::class)
class ScrollGestureTest {
    private val mouse = PaneModes(mouse = "press", mouseSgr = true, altScroll = true, altScreen = true)
    private val pager = PaneModes(altScroll = true, altScreen = true)

    // The pointer is over the pane long before the patch that says what is in it, and a gesture
    // detector that captured the dialect at its first event kept it until the pane was reopened:
    // cursor keys into Claude's composer walk its prompt history (#613).
    @Test
    fun aDialectLearntAfterTheFirstPointerEventIsTheOneSent() = runComposeUiTest {
        val rig = rigged(agent = null, cmd = "node")
        rig.wheel(-1f)
        onRoot().performTouchInput { swipeUnhurried(steps = 4) }
        rig.pass(2000)

        rig.herdSays("claude", "node")
        val from = rig.io.sent.size
        repeat(10) { rig.wheel(-1f) }
        onRoot().performTouchInput { swipeUnhurried(steps = 10) }
        rig.pass(1000)
        assertTrue(rig.io.sent.size > from, "nothing was sent at all")
        assertEquals(0, rig.io.keysSent(from), "Claude was sent cursor keys by a gesture that started before it was named")
    }

    @Test
    fun aModeSetAfterTheFirstPointerEventIsFollowed() = runComposeUiTest {
        val rig = rigged(agent = null, cmd = "vim", modes = pager)
        rig.wheel(-1f)
        rig.pass(1000)
        rig.herdSays(null, "vim", mouse)
        val from = rig.io.sent.size
        repeat(4) { rig.wheel(-1f) }
        rig.pass(1000)
        assertTrue(rig.io.sent.size > from, "nothing was sent at all")
        assertEquals(0, rig.io.keysSent(from), "vim took the mouse and was still sent cursor keys")
    }

    @Test
    fun aTapFollowsTheHarnessAsItIsNow() = runComposeUiTest {
        val rig = rigged(agent = null, cmd = "node")
        val at = Offset(200f, rig.session.grid.originY + rig.cell * 6.5f)
        onRoot().performTouchInput { click(at) }
        rig.pass(600)
        assertEquals(0, rig.io.sent.size, "an unnamed program was clicked into")
        rig.herdSays("claude", "claude")
        onRoot().performTouchInput { click(at) }
        rig.pass(600)
        assertEquals(2, rig.io.sent.size, "the tap was answered from before the harness was named: ${rig.io.sent.map { it.text.drop(1) }}")
    }

    // A frame answers the pump that is writing. Told to another one, every write after a patch
    // waits out the 150 ms given to a write nothing answers.
    @Test
    fun aFrameAnswersThePumpThatIsWriting() = runComposeUiTest {
        val pane = Phone.shell(rows = 8, caretRow = 3)
        val rig = rigged(pane, agent = "claude", cmd = "claude")
        rig.spendTheSurface()
        onRoot().performTouchInput { swipeUnhurried(steps = 2) }
        rig.pass(1000)
        rig.herdSays("claude", "claude", mouse)
        rig.pass(1000)

        onRoot().performTouchInput {
            down(Offset(width / 2f, 100f))
            moveBy(Offset(0f, 30f), delayMillis = 8)
            moveBy(Offset(0f, 3.2f * rig.cell), delayMillis = 8)
        }
        rig.pass(48)
        val from = rig.io.sent.size
        assertTrue(from > 0, "nothing was sent")
        runOnIdle { pane.applyPatch(ServerMsg.GridPatch(Phone.PANE, listOf(RowDiff(1, listOf(Run(0, "moved")))), null, emptyList())) }
        rig.pass(16)
        onRoot().performTouchInput { moveBy(Offset(0f, 3.2f * rig.cell), delayMillis = 8) }
        rig.pass(64)
        assertTrue(rig.io.sent.size > from, "a write the frame had answered was still waited on")
        onRoot().performTouchInput { up() }
    }

    // Travel queued for a program that has gone is bytes typed at whatever took its place.
    @Test
    fun travelQueuedForAProgramThatWentIsNotTypedAtTheNextOne() = runComposeUiTest {
        val rig = rigged()
        rig.spendTheSurface()
        repeat(40) { rig.wheel(-1f) }
        rig.pass(TICK)
        rig.io.store.accept(herd(null, null))
        rig.pass(50)
        val left = rig.io.sent.size
        rig.pass(2000)
        assertEquals(left, rig.io.sent.size, "the pane went back to its prompt and was still being written to")
    }

    // Claude ramps reports that land within 40 ms of each other (#567), so a report a row moved it
    // up to 4.7 times as far as the wheel travelled.
    @Test
    fun aFastWheelMovesClaudeAsFarAsItTravelled() = runComposeUiTest {
        for ((events, gap) in listOf(20 to 16L, 12 to 35L, 8 to 100L, 4 to 8L)) {
            val rig = rigged()
            rig.spendTheSurface()
            val from = rig.io.sent.size
            repeat(events) {
                rig.wheel(-1f)
                mainClock.advanceTimeBy(gap, ignoreFrameDuration = true)
            }
            rig.pass(1500)
            assertEquals(events * 3, rig.io.claudeRows(from), "$events notches $gap ms apart")
        }
    }

    @Test
    fun turningTheWheelRoundLosesNothing() = runComposeUiTest {
        val rig = rigged()
        rig.spendTheSurface()
        val from = rig.io.sent.size
        repeat(6) {
            rig.wheel(-1f)
            rig.pass(100)
        }
        rig.pass(1000)
        assertEquals(18, rig.io.claudeRows(from))
        repeat(2) {
            rig.wheel(1f)
            rig.pass(250)
        }
        rig.pass(1000)
        assertEquals(12, rig.io.claudeRows(from), "the first notch back was swallowed")
    }

    @Test
    fun whatTheSurfaceCouldNotGiveOfANotchIsTheProgramsOwn() = runComposeUiTest {
        val rig = rigged(Phone.filled(rows = 90, caretRow = 6))
        rig.spendTheSurface(left = rig.cell)
        val from = rig.io.sent.size
        rig.wheel(-1f)
        rig.pass(1000)
        assertEquals(rig.view.maxScroll, rig.view.scrollY, 0.01f, "the surface kept its last row")
        assertEquals(2, rig.io.claudeRows(from), "a three-row notch over one row of surface")
    }

    @Test
    fun whatTheSurfaceCouldNotGiveOfADragIsTheProgramsOwn() = runComposeUiTest {
        val rig = rigged(Phone.filled(rows = 90, caretRow = 6))
        rig.spendTheSurface(left = rig.cell)
        val from = rig.io.sent.size
        onRoot().performTouchInput {
            down(Offset(width / 2f, 300f))
            moveBy(Offset(0f, 30f), delayMillis = 8)
            moveBy(Offset(0f, 10f * rig.cell + 0.5f), delayMillis = 8)
            moveBy(Offset(0f, 0.01f), delayMillis = 300)
            moveBy(Offset(0f, 0.01f), delayMillis = 300)
            up()
        }
        rig.pass(1000)
        assertTrue(rig.io.claudeRows(from) >= 9, "a ten-row move over one row of surface gave the program ${rig.io.claudeRows(from)}")
    }

    // A trackpad and a thumb are never straight, and a pixel of drift an event panned a wide grid
    // and took the axis from the caret (`pannedAway`).
    @Test
    fun aVerticalScrollThatDriftsDoesNotPan() = runComposeUiTest {
        val rig = rigged(ringed(), agent = null)
        assertTrue(rig.view.minPanX < -50f, "the grid has to overrun the window sideways, or nothing is tested")
        val before = rig.view.panX
        onRoot().performTouchInput {
            down(Offset(width / 2f, 200f))
            repeat(40) { moveBy(Offset(-1f, 10f), delayMillis = 8) }
            up()
        }
        rig.pass(2000)
        assertEquals(before, rig.view.panX, 0.01f, "a thumb's drift panned the grid")
        assertTrue(rig.view.scrollY > 0f, "the drag went nowhere")

        repeat(40) {
            rig.wheel(0.02f, ScrollWheel.Horizontal)
            rig.wheel(-0.2f)
            rig.pass(8)
        }
        assertEquals(before, rig.view.panX, 0.01f, "a trackpad's drift panned the grid")
    }

    @Test
    fun aDeliberateTurnSidewaysStillPans() = runComposeUiTest {
        val rig = rigged(ringed(), agent = null)
        val before = rig.view.panX
        onRoot().performTouchInput {
            down(Offset(300f, 300f))
            repeat(20) { moveBy(Offset(0f, 10f), delayMillis = 8) }
            repeat(15) { moveBy(Offset(-10f, 1f), delayMillis = 8) }
            moveBy(Offset(0.01f, 0f), delayMillis = 300)
            up()
        }
        rig.pass(1000)
        assertTrue(rig.view.panX < before - 80f, "150 px sideways inside one drag panned ${before - rig.view.panX}")
    }

    @Test
    fun aDiagonalDragMovesBothAxes() = runComposeUiTest {
        val rig = rigged(ringed(), agent = null)
        val (x, y) = rig.view.panX to rig.view.scrollY
        onRoot().performTouchInput {
            down(Offset(350f, 300f))
            repeat(15) { moveBy(Offset(-10f, 10f), delayMillis = 8) }
            moveBy(Offset(0.01f, 0f), delayMillis = 300)
            up()
        }
        rig.pass(1000)
        assertTrue(rig.view.panX < x - 80f && rig.view.scrollY > y + 80f, "pan ${rig.view.panX - x}, scroll ${rig.view.scrollY - y}")
    }

    // A ring pane coasts under a thrown finger and a Claude pane stopped dead with it.
    @Test
    fun aThrownFingerCarriesOnIntoTheProgramAndStops() = runComposeUiTest {
        val rig = rigged()
        rig.spendTheSurface()
        val from = rig.io.sent.size
        onRoot().performTouchInput { swipeUnhurried(steps = 15, px = 30f) }
        val lift = mainClock.currentTime
        rig.pass(4000)
        val coasted = rig.io.claudeRows(from) - (15 * 30f / rig.cell).roundToInt()
        val screen = ((rig.session.grid.contentBottom - rig.session.grid.contentTop) / rig.cell).roundToInt()
        assertTrue(coasted > 3, "the throw ended at the lift: $coasted rows after it")
        assertTrue(coasted <= screen + 5, "a throw carried $coasted rows past the lift on a $screen-row screen")
        assertTrue(rig.io.sent.last().at - lift < 1500, "still sending ${rig.io.sent.last().at - lift} ms after the lift")
        assertTrue(rig.io.sent.zipWithNext { a, b -> b.at - a.at }.none { it in 25..59 }, "a write went out inside the band jitter decides")
    }

    @Test
    fun aTouchStopsAThrowIntoTheProgram() = runComposeUiTest {
        val rig = rigged()
        rig.spendTheSurface()
        onRoot().performTouchInput { swipeUnhurried(steps = 15, px = 30f) }
        rig.pass(48)
        onRoot().performTouchInput { down(Offset(200f, 300f)) }
        rig.pass(300)
        val held = rig.io.sent.size
        rig.pass(300)
        assertEquals(held, rig.io.sent.size, "a finger on the pane did not stop the throw")
        onRoot().performTouchInput { up() }
    }
}

@OptIn(ExperimentalTestApi::class)
private fun TouchInjectionScope.swipeUnhurried(steps: Int, px: Float = 20f) {
    down(Offset(width / 2f, 150f))
    repeat(steps) { moveBy(Offset(0f, px), delayMillis = 8) }
    up()
}
