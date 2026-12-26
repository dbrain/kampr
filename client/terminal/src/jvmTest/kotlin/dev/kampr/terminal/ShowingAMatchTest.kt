package dev.kampr.terminal

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.wire.FindMatch
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.terminal.render.GridPoint
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val HISTORY = 200
private const val GRID = 40

@OptIn(ExperimentalTestApi::class)
class ShowingAMatchTest {
    @Test
    fun aMatchAskedForIsScrolledToAndSelectedAndOutputLeavesItThere() = listOf(0, 20, 120, HISTORY + GRID - 1).forEach { up ->
        runComposeUiTest {
            val pane = Phone.filled(rows = GRID)
            fun history(from: Int, count: Int) = pane.applyScrollback(
                ServerMsg.Scrollback(
                    pane = Phone.PANE,
                    fromTop = from,
                    rows = (from until from + count).map { RowDiff(it, listOf(Run(0, "history $it"))) },
                    totalRows = count,
                    complete = true,
                    capped = false,
                ),
            )
            history(0, HISTORY)
            val session = PaneSession(Phone.PANE)
            phoneTerminal(pane, session)

            runOnIdle { pane.findAt = FindMatch(up, 80, up, 85, "") }
            waitForIdle()

            val row = GRID - 1 - up
            val surfaceRow = HISTORY + row
            fun shown() = rowTop(pane, session, row) >= Phone.HEADER && rowBottom(pane, session, row) <= stripTop()
            assertTrue(shown(), "the match $up rows up is at ${rowTop(pane, session, row)}")
            assertTrue(session.grid.originX + 85 * session.grid.cellWidth <= with(density) { 411 * density }, "its column is off the side")
            assertEquals(GridPoint(surfaceRow, 80), session.view.selection?.start)
            assertNull(pane.findAt, "the ask outlived its answer")

            if (up == 120) {
                history(HISTORY, 30)
                waitForIdle()
                assertTrue(rowTop(pane, session, row - 30) >= Phone.HEADER && rowBottom(pane, session, row - 30) <= stripTop(), "output took the match away")
            }
        }
    }
}
