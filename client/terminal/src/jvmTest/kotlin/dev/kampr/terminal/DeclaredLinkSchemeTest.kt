package dev.kampr.terminal

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val LABEL = "see the docs"

private fun paneLinking(uri: String): PaneState {
    val pane = PaneState(Phone.PANE, StyleTable())
    pane.applyReset(
        ServerMsg.GridReset(
            pane = Phone.PANE,
            cols = 94,
            rows = 40,
            rowsData = listOf(RowDiff(0, listOf(Run(0, LABEL, l = 0)))),
            cursor = Cursor(LABEL.length, 0, true),
            links = listOf(uri),
        ),
    )
    return pane
}

// An OSC 8 target is whatever the program in the pane wrote, so only a scheme that can do nothing
// but navigate is handed to the platform. Anything else is offered as text to copy.
@OptIn(ExperimentalTestApi::class)
class DeclaredLinkSchemeTest {
    @Test
    fun aWebOrMailLinkIsOpened() = runComposeUiTest {
        for (uri in listOf("https://herdr.dev/docs", "http://192.168.1.6:8790/", "mailto:ops@example.com")) {
            val session = PaneSession(Phone.PANE)
            val browsed = mutableListOf<String>()
            gridTerminal(paneLinking(uri), session, Route(words("x")), browsed = browsed)
            tapCell(session, 0, 2)
            onNodeWithContentDescription("Open $uri").performClick()
            waitForIdle()
            assertEquals(listOf(uri), browsed)
        }
    }

    @Test
    fun anyOtherSchemeIsOnlyCopied() = runComposeUiTest {
        for (uri in listOf("javascript:alert(1)", "file:///etc/passwd", "intent://scan#Intent;scheme=zxing;end", "ssh://host", "x-kampr:open")) {
            val session = PaneSession(Phone.PANE)
            val browsed = mutableListOf<String>()
            val board = gridTerminal(paneLinking(uri), session, Route(words("x")), browsed = browsed)
            tapCell(session, 0, 2)
            assertTrue(
                onAllNodesWithContentDescription("Open $uri").fetchSemanticsNodes().isEmpty(),
                "$uri was offered to the platform to open",
            )
            onNodeWithContentDescription("Copy $uri").performClick()
            waitForIdle()
            assertEquals(uri, board.held)
            assertTrue(browsed.isEmpty(), "$uri was opened: $browsed")
        }
    }
}
