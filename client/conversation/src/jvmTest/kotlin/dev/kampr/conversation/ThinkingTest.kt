package dev.kampr.conversation

import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.LiveTurn
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals

private const val WORKER = "s1.s1"

private fun live(tokens: Long, text: String = "") = LiveTurn(text, thinking = tokens, thought = "live")

private fun words(text: String, start: Boolean = false, id: String = "live", sub: String? = null) = ServerMsg.ConvoThought(PANE_ID, sub, id, start, text)

private fun asks() = RecordingIo.sent.filterIsInstance<ClientMsg.ConvoThink>()

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.count(text: String) = onAllNodesWithText(text, substring = true, useUnmergedTree = true).fetchSemanticsNodes().size

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.tell(store: KamprStore, vararg frames: ServerMsg) {
    runOnIdle { frames.forEach(store::accept) }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
class ThinkingTest {
    @BeforeTest
    fun fresh() = RecordingIo.sent.clear()

    // The operator's report: a model that thinks for minutes looked like one doing nothing.
    @Test
    fun aThoughtInProgressTicksAndItsWordsAreAskedForOnlyWhenOpened() = runComposeUiTest {
        val store = seamStore(ServerMsg.ConvoState(PANE_ID, "running"), ServerMsg.ConvoLive(PANE_ID, live(0)))
        seamView(PORTRAIT, store.pane(PANE_ID))
        onNodeWithContentDescription("Show the thinking, Thinking").assertExists()
        tell(store, ServerMsg.ConvoLive(PANE_ID, live(2400)), words("unasked for"))
        assertEquals(0, count("unasked for"))
        assertEquals(emptyList(), asks())

        onNodeWithContentDescription("Show the thinking, Thinking · ~2.4k tokens").performClick()
        waitForIdle()
        assertEquals(listOf(ClientMsg.ConvoThink(PANE_ID, null, "live", true)), asks())
        tell(store, words("First the par", start = true), words("ser.\nThen the rest"))
        onNodeWithText("First the parser.", useUnmergedTree = true).assertExists()
        onNodeWithText("Then the rest", useUnmergedTree = true).assertExists()
        onNodeWithContentDescription("Copy the thinking").assertIsDisplayed()

        // The next message's thinking goes on in the row the reader opened.
        tell(store, ServerMsg.ConvoLive(PANE_ID, LiveTurn()))
        assertEquals(0, count("First the parser."))
        tell(store, ServerMsg.ConvoLive(PANE_ID, live(50)), words("A new thought", start = true))
        onNodeWithText("A new thought", useUnmergedTree = true).assertExists()
        assertEquals(1, asks().size)

        onNodeWithContentDescription("Hide the thinking", substring = true).performClick()
        waitForIdle()
        assertEquals(ClientMsg.ConvoThink(PANE_ID, null, "live", false), asks().last())
        assertEquals(0, count("A new thought"))
    }

    // Its words are no turn, so nothing else tells the list it got longer.
    @Test
    fun aReaderAtTheEndStaysThereWhileAnOpenThoughtGrows() = runComposeUiTest {
        val store = seamStore(ServerMsg.ConvoLive(PANE_ID, live(50)), turns = 8)
        seamView(PORTRAIT, store.pane(PANE_ID))
        onNodeWithContentDescription("Show the thinking", substring = true).performClick()
        waitForIdle()
        tell(store, words("line 0", start = true))
        for (n in 1..80) tell(store, words("\nline $n"))
        onNodeWithText("line 80", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun aRecordedThoughtIsFetchedWhenItIsOpened() = runComposeUiTest {
        val blocks = listOf(Block.Think("m9.0", 840), Block.Md("Found it."))
        val store = seamStore(ServerMsg.ConvoTurn(PANE_ID, listOf(Turn("m9", "assistant", null, blocks))))
        seamView(PORTRAIT, store.pane(PANE_ID))
        onNodeWithContentDescription("Show the thinking, Thought · ~840 tokens").performClick()
        waitForIdle()
        assertEquals(listOf(ClientMsg.ConvoThink(PANE_ID, null, "m9.0", true)), asks())
        tell(store, words("", start = true, id = "m9.0"))
        onNodeWithText("its words are no longer held", useUnmergedTree = true).assertExists()
        tell(store, words("It was the parser", start = true, id = "m9.0"))
        onNodeWithText("It was the parser", useUnmergedTree = true).assertExists()
    }

    @Test
    fun aNodeThatCountsThinkingAndHasNoWordsOffersNone() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoLive(PANE_ID, LiveTurn(thinking = 300))))
        onNodeWithContentDescription("Thinking · ~300 tokens").assertExists()
        assertEquals(0, onAllNodesWithContentDescription("Show the thinking", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun anOpenThoughtIsAskedForAgainOnceTheNodeHasOpenedTheConversationAgain() = runComposeUiTest {
        val store = seamStore(ServerMsg.ConvoLive(PANE_ID, live(50)))
        seamView(PORTRAIT, store.pane(PANE_ID))
        onNodeWithContentDescription("Show the thinking", substring = true).performClick()
        waitForIdle()
        runOnIdle { store.markStale() }
        tell(store, ServerMsg.ConvoAbilities(PANE_ID, SEAM_HEADLESS), ServerMsg.ConvoLive(PANE_ID, live(100)))
        assertEquals(2, asks().count { it.open })
    }

    @Test
    fun aWorkersThinkingIsDrawnInItsOwnTranscript() = runComposeUiTest {
        val launch = Turn("z1", "assistant", null, listOf(Block.Sub(WORKER, "worker", "Scout")))
        val store = seamStore(ServerMsg.ConvoTurn(PANE_ID, listOf(launch)))
        seamView(PORTRAIT, store.pane(PANE_ID))
        onNodeWithContentDescription("Open the conversation with worker — Scout").performClick()
        waitForIdle()
        val asked = Turn("m1", "user", null, listOf(Block.Md("look at the parser")))
        tell(
            store,
            ServerMsg.Convo(PANE_ID, null, false, listOf(asked), fresh = true, sub = WORKER),
            ServerMsg.ConvoSubLive(PANE_ID, WORKER, live(1200)),
        )
        onNodeWithContentDescription("Show the thinking, Thinking · ~1.2k tokens").performClick()
        waitForIdle()
        assertEquals(listOf(ClientMsg.ConvoThink(PANE_ID, WORKER, "live", true)), asks())
        tell(store, words("the parent's", start = true), words("Reading it now", start = true, sub = WORKER))
        onNodeWithText("Reading it now", useUnmergedTree = true).assertExists()
        assertEquals(0, count("the parent's"))

        onNodeWithContentDescription("Back to the pane's own transcript").performClick()
        waitForIdle()
        assertEquals(ClientMsg.ConvoThink(PANE_ID, WORKER, "live", false), asks().last())
    }
}
