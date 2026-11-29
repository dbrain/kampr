package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import dev.kampr.conversation.md.Align
import dev.kampr.conversation.md.MarkdownTable
import dev.kampr.conversation.md.MdBlock
import dev.kampr.conversation.md.shareRoom
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val LONG = "→ the pane reads the outer box rather than the layout rect because the column it keeps back belongs to the scrollbar"

@OptIn(ExperimentalTestApi::class)
class TableWidthTest {
    @Test
    fun aColumnIsItsTextsWidthWhereThatFits() {
        assertEquals(listOf(60f, 400f), shareRoom(listOf(60f, 400f), cap = 230f, available = 500f))
    }

    @Test
    fun theRoomLeftOverGoesToTheColumnsThatWrapAndTheTableEndsAtTheEdge() {
        val (short, long) = shareRoom(listOf(60f, 900f), cap = 230f, available = 500f)
        assertEquals(60f, short)
        assertEquals(440f, long, 0.5f)
    }

    @Test
    fun theLongerColumnGetsTheMoreOfIt() {
        val (short, few, many) = shareRoom(listOf(60f, 300f, 1200f), cap = 230f, available = 800f)
        assertEquals(60f, short)
        assertTrue(few in 230f..300f && many > few * 1.5f, "$few and $many")
        assertTrue(short + few + many in 798f..800f, "${short + few + many}")
    }

    @Test
    fun whereEvenTheCappedColumnsOverflowNoneShrinksAndTheTableScrolls() {
        assertEquals(listOf(230f, 230f, 100f), shareRoom(listOf(900f, 300f, 100f), cap = 230f, available = 358f))
    }

    @Test
    fun aTableThatWrapsIsAsWideAsItsPane() {
        for (pane in listOf(358.dp, 700.dp)) {
            assertEquals(true to pane.value.toInt(), drawn(pane, LONG))
        }
    }

    @Test
    fun aTableThatDoesNotWrapIsNoWiderThanItsWords() {
        val (_, width) = drawn(700.dp, "short")
        assertTrue(width < 300, "$width")
    }

    private fun drawn(pane: Dp, cell: String): Pair<Boolean, Int> {
        var out = false to 0
        runComposeUiTest {
            setContent {
                CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone)) {
                    Box(Modifier.size(pane, 800.dp)) {
                        MarkdownTable(
                            MdBlock.Table(listOf("theme", "what it does"), listOf(listOf("soft", cell)), listOf(Align.Start, Align.Start)),
                            "",
                            Modifier.testTag("table"),
                        )
                    }
                }
            }
            val scrolls = onAllNodesWithText("swipe the table", substring = true).fetchSemanticsNodes().isNotEmpty()
            onNodeWithText(cell).assertExists()
            out = !scrolls to onNodeWithTag("table").getUnclippedBoundsInRoot().width.value.toInt()
        }
        return out
    }
}
