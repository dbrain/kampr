package dev.kampr.conversation

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.PendingOption
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertTrue

private val LONG = PLAN_ASK.copy(context = "## Opening\n\n" + (1..90).joinToString("\n") { "- step $it of the migration" })

private fun presented(state: String, plan: String, said: String? = null) = listOfNotNull(
    Block.Tool("ExitPlanMode", null, null, state),
    Block.Code("markdown", plan, PLAN_ROLE),
    said?.let { Block.Code(null, it, TOOL_OUTPUT) },
)

private fun turn(id: String, blocks: List<Block>) = ServerMsg.ConvoTurn(PANE_ID, listOf(Turn(id, "assistant", null, blocks)))

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.count(text: String) = onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().size

@OptIn(ExperimentalTestApi::class)
class PlanTest {
    @Test
    fun aStandingPlanIsReadInTheTranscriptFromItsTopAndAnsweredUnderIt() {
        for (ask in listOf(PLAN_ASK, LONG, PLAN_ASK.copy(source = "screen", id = null), PLAN_ASK.copy(kind = null))) {
            runComposeUiTest {
                seamView(PORTRAIT, seamPane(ask, turns = 12))
                onNodeWithText(if (ask.context == LONG.context) "Opening" else "Steps", useUnmergedTree = true).assertIsDisplayed()
                assertEquals(1, count("Waiting for you"))
                assertEquals(0, count("## Steps"), "the plan's markdown was drawn as its source")
                val root = onRoot().fetchSemanticsNode().boundsInRoot
                val last = onNodeWithContentDescription("Answer 3, No, keep planning").fetchSemanticsNode().boundsInRoot
                assertTrue(last.bottom <= root.bottom && last.height > 1f, "the last answer is at $last in $root")
                val card = onNodeWithContentDescription("The agent is asking:", substring = true).fetchSemanticsNode().boundsInRoot
                assertTrue(card.height <= root.height * 0.5f, "the answers took ${card.height} of ${root.height}")
            }
        }
    }

    @Test
    fun aPlanThatFitsIsWholeAboveItsAnswers() = runComposeUiTest {
        val store = seamStore(turns = 12)
        seamView(PORTRAIT, store.pane(PANE_ID))
        store.accept(PLAN_ASK.copy(context = "## Opening\n\n- the only step"))
        waitForIdle()
        val step = onNodeWithText("the only step", substring = true, useUnmergedTree = true).fetchSemanticsNode()
        val card = onNodeWithContentDescription("The agent is asking:", substring = true).fetchSemanticsNode().boundsInRoot
        val foot = step.positionInRoot.y + step.size.height
        assertTrue(foot <= card.top, "the plan ends at $foot, under answers that start at ${card.top}")
        onNodeWithText("Opening", useUnmergedTree = true).assertIsDisplayed()
    }

    // The answers are Claude's own and come in more than one shape, so the card under the plan grows
    // after it was aimed at: the words field opening, and the five answers of a screen's dialog.
    @Test
    fun aPlanStaysAtItsTopAsTheCardUnderItGrows() = runComposeUiTest {
        val short = PLAN_ASK.copy(context = "## Opening\n\n" + (1..9).joinToString("\n") { "- step $it" })
        val store = seamStore(short, turns = 12)
        seamView(PORTRAIT, store.pane(PANE_ID))
        val grown = short.options.take(2) + listOf(
            PendingOption("3", "Tell Claude what to change", text = true),
            PendingOption("4", "Yes, with this feedback", text = true),
        )
        store.accept(short.copy(options = grown))
        waitForIdle()
        onNodeWithContentDescription("Answer 4, Yes, with this feedback").performClick()
        waitForIdle()
        onNodeWithText("Opening", useUnmergedTree = true).assertIsDisplayed()
        val root = onRoot().fetchSemanticsNode().boundsInRoot
        val words = onNodeWithText("Send", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertTrue(words.bottom <= root.bottom, "the Send is at $words in $root")
    }

    @Test
    fun aReaderPartWayDownAPlanStaysThereWhenATurnArrives() = runComposeUiTest {
        val store = seamStore(LONG, turns = 12)
        seamView(PORTRAIT, store.pane(PANE_ID))
        onRoot().performTouchInput { swipeUp(startY = height * 0.5f, endY = height * 0.2f, durationMillis = 400) }
        waitForIdle()
        val at = { onNodeWithText("step 20 of the migration", substring = true, useUnmergedTree = true).fetchSemanticsNode().positionInRoot }
        val before: Offset = at()
        store.accept(turn("later", listOf(Block.Md("a word while you read"))))
        waitForIdle()
        assertTrue(kotlin.math.abs(at().y - before.y) < 120f, "the plan moved from $before to ${at()}")
        assertEquals(1, count("Waiting for you"))
    }

    @Test
    fun anAnsweredPlanStaysInTheTranscriptWithHowItWasAnswered() = runComposeUiTest {
        val store = seamStore(PLAN_ASK)
        seamView(PORTRAIT, store.pane(PANE_ID))
        store.accept(PLAN_ASK.copy(question = null, context = null, options = emptyList(), kind = null))
        store.accept(turn("p1", presented("error", "# First draft", "use fewer steps")))
        store.accept(turn("p2", presented("done", "# Second draft")))
        waitForIdle()
        assertEquals(0, count("Waiting for you"))
        assertEquals(1, count("Changes asked for"))
        assertEquals(1, count("use fewer steps"))
        assertEquals(0, count("First draft"), "a plan that was replaced is put away")
        assertEquals(1, count("Approved"))
        assertEquals(1, count("Second draft"))
        onNodeWithContentDescription("Show the plan, Changes asked for").performScrollTo().performClick()
        waitForIdle()
        assertEquals(1, count("First draft"))
    }

    // A headless source may carry the call while it is still being asked about.
    @Test
    fun aPlanThatIsBothAskedAndInTheTranscriptIsDrawnOnce() = runComposeUiTest {
        val store = seamStore(PLAN_ASK)
        store.accept(turn("p1", presented("running", PLAN_ASK.context!!)))
        seamView(PORTRAIT, store.pane(PANE_ID))
        assertEquals(1, count("Waiting for you"))
        assertEquals(1, count("Steps"))
    }

    @Test
    fun aPlanIsNeverPutAwayInARunOfCalls() {
        val call = { id: String -> Turn(id, "assistant", null, listOf(Block.Tool("Read", "a.rs", null, "done"))) }
        val rows = transcriptRows(
            listOf(call("1"), call("2"), call("3"), Turn("p", "assistant", null, presented("done", "# P")), call("4")),
            "",
        )
        assertTrue(rows.any { it is TranscriptRow.One && it.turn.id == "p" }, "$rows")
        assertIs<Piece.Plan>(groupBlocks(presented("done", "# P")).single())
    }

    // What an older node writes: the call and nothing to read.
    @Test
    fun aPlanWithNothingToReadIsStillACall() {
        assertIs<Piece.Call>(groupBlocks(listOf(Block.Tool("ExitPlanMode", null, null, "done"))).single())
    }
}
