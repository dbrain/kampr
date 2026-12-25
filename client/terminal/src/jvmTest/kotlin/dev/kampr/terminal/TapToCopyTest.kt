package dev.kampr.terminal

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.Density
import dev.kampr.shared.model.PaneState
import dev.kampr.terminal.render.GridPoint
import dev.kampr.terminal.render.Selection
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val LISTING = "Cargo.toml  README.md  src"
private const val ADDRESS = "    inet 192.168.1.6/24 brd 192.168.1.255"

// *"single filenames tends to not work and ip addresses etc. i need to drag and the drag is real annoying"*
@OptIn(ExperimentalTestApi::class)
class TapToCopyTest {
    private val session = PaneSession(Phone.PANE)

    private fun ComposeUiTest.showing(vararg lines: String, readOnly: Boolean = false) = gridTerminal(paneShowing(*lines), session, Route(words(""), readOnly))

    private fun ComposeUiTest.copied(board: HeldClipboard, text: String) {
        onNodeWithContentDescription("Copy $text").performClick()
        waitForIdle()
        assertEquals(text, board.held)
    }

    private fun cell(row: Int, col: Int) = session.grid.centreOf(GridPoint(row, col))

    private fun ComposeUiTest.longPress(at: Offset, then: List<Offset> = emptyList()) {
        onRoot().performTouchInput {
            down(at)
            advanceEventTime(1_000)
            then.forEach(::moveTo)
            up()
        }
        waitForIdle()
    }

    @Test
    fun aFilenameAndAnAddressAreOneTapAndStillRaiseTheKeyboard() = runComposeUiTest {
        val board = showing(LISTING, ADDRESS)
        tapCell(session, 0, LISTING.indexOf("README"))
        assertTrue(session.keyboardOpen, "an offer to copy took the keyboard away")
        copied(board, "README.md")
        tapCell(session, 1, ADDRESS.indexOf("192"))
        copied(board, "192.168.1.6/24")
    }

    @Test
    fun aTapThatGuessedWrongIsCorrectedWithoutADrag() = runComposeUiTest {
        val board = showing(LISTING, ADDRESS)
        tapCell(session, 1, ADDRESS.indexOf("192"))
        onNodeWithContentDescription("Less: 192.168.1.6").performClick()
        waitForIdle()
        assertEquals(Selection(GridPoint(1, 9), GridPoint(1, 19)), session.view.targetSpan)
        copied(board, "192.168.1.6")
    }

    @Test
    fun aWordOfASentenceIsNotOffered() = runComposeUiTest {
        showing("The quick brown fox jumps")
        tapCell(session, 0, 11)
        assertNull(session.view.target)
        assertTrue(session.keyboardOpen)
    }

    @Test
    fun aTapToTypeAtAnAgentsBoxOffersNothing() = runComposeUiTest {
        val claude = arrayOf("Read README.md", "❯ fix notes.md", "  ⏵⏵ auto mode on (shift+tab to cycle)", "  main · 3f2a9c81b7de")
        gridTerminal(paneShowing(*claude, caretRow = 1), session, Route(words(""), agent = "claude"))
        for ((row, word) in listOf(1 to "fix", 2 to "auto", 2 to "shift", 3 to "main", 3 to "3f2a")) {
            tapCell(session, row, claude[row].indexOf(word))
            assertNull(session.view.target, "a tap on $word at the reply box offered a copy")
            assertTrue(session.keyboardOpen)
        }
        tapCell(session, 0, claude[0].indexOf("README"))
        assertEquals("README.md", session.view.target?.text)
    }

    // A finger is never quite still, and the selection used to follow it off the word at once.
    @Test
    fun aLongPressKeepsTheTokenItTookUntilTheFingerLeavesIt() = runComposeUiTest {
        showing(LISTING)
        val at = cell(0, 15)
        val readme = Selection(GridPoint(0, 12), GridPoint(0, 20))
        longPress(at, listOf(at + Offset(2f, 1f)))
        assertEquals(readme, session.view.selection)
        onNodeWithContentDescription("Select more").performClick()
        waitForIdle()
        assertEquals(Selection(GridPoint(0, 0), GridPoint(0, LISTING.length - 1)), session.view.selection)
        onNodeWithContentDescription("Select less").performClick()
        waitForIdle()
        assertEquals(readme, session.view.selection)

        longPress(at, listOf(cell(0, 24)))
        assertEquals(Selection(GridPoint(0, 12), GridPoint(0, 24)), session.view.selection)
    }

    @Test
    fun eachClickPastTheFirstTakesMore() = runComposeUiTest {
        val board = showing(ADDRESS)
        for (want in listOf(null, "192.168.1.6/24", ADDRESS.trim())) {
            onRoot().performMouseInput {
                moveTo(cell(0, 10))
                press()
                release()
            }
            waitForIdle()
            assertEquals(want, board.held)
        }
    }

    // Either end can be pulled past the other, and a phone's pixels are not dp.
    @Test
    fun aHandleMovesItsOwnEndByAsFarAsTheFingerGoes() = runComposeUiTest {
        showing(LISTING, ADDRESS, LISTING)
        val grid = session.grid
        for (reversed in listOf(false, true)) {
            val (from, to) = GridPoint(1, 9) to GridPoint(1, 19)
            session.view.selection = if (reversed) Selection(to, from) else Selection(from, to)
            waitForIdle()
            onNodeWithContentDescription("Selection start handle").performTouchInput {
                down(center)
                repeat(4) { moveBy(Offset(-grid.cellWidth, 0f)) }
                up()
            }
            waitForIdle()
            val now = session.view.selection!!
            assertEquals(GridPoint(1, 5) to to, now.start to now.end, "reversed: $reversed")
        }
    }
}
