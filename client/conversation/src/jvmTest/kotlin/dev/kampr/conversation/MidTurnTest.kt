package dev.kampr.conversation

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.UNSEEN_AFTER_MS
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.Running
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.Turn
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

private const val WORDS = "and then run the client gate too"
private val RUNNING = ServerMsg.ConvoState(PANE_ID, "running")

@OptIn(ExperimentalTestApi::class)
class MidTurnTest {
    private val inputs get() = RecordingIo.sent.filterIsInstance<ClientMsg.InputText>()

    private fun ComposeUiTest.count(label: String) = onAllNodesWithContentDescription(label, substring = true).fetchSemanticsNodes().size

    @Test
    fun sendNowCarriesTheWordsRatherThanStoppingTheTurn() = runComposeUiTest {
        RecordingIo.sent.clear()
        val pane = seamPane(RUNNING)
        pane.draft = WORDS
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Send this reply now", substring = true).performClick()
        waitForIdle()
        val sent = inputs.single()
        assertEquals(WORDS to "now", sent.text to sent.queue)
        assertNotNull(sent.id)
        assertEquals(0, RecordingIo.sent.filterIsInstance<ClientMsg.ConvoSteer>().size)
    }

    // muffit hands a message to the running turn: it neither waits nor needs the turn stopped.
    @Test
    fun aMessageToARunningMuffitGoesWholeAndTheTurnGoesOn() = runComposeUiTest {
        RecordingIo.sent.clear()
        val pane = seamPane(RUNNING, abilities = SEAM_HEADLESS.copy(input = listOf("images", "unqueue")))
        pane.draft = WORDS
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Send this reply into the running turn", substring = true).performClick()
        waitForIdle()
        val sent = inputs.single()
        assertEquals(WORDS, sent.text)
        assertNotNull(sent.id)
        assertEquals(0, RecordingIo.sent.filterIsInstance<ClientMsg.ConvoSteer>().size)
    }

    @Test
    fun aResendIsTheSameMessageAgain() = runComposeUiTest {
        RecordingIo.sent.clear()
        val pane = seamPane(ServerMsg.ConvoState(PANE_ID, "idle"))
        pane.draft = WORDS
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Send this reply", substring = true).performClick()
        mainClock.advanceTimeBy(UNSEEN_AFTER_MS + 1_000)
        waitForIdle()
        onNodeWithContentDescription("Resend this reply").performClick()
        waitForIdle()
        assertEquals(listOf(WORDS, WORDS), inputs.map { it.text })
        assertEquals(1, inputs.map { it.id }.distinct().size)
    }

    @Test
    fun aMessageWaitingBehindALongTurnIsNotSaidToBeUnseen() = runComposeUiTest {
        val pane = seamPane(RUNNING)
        pane.draft = WORDS
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Queue this reply", substring = true).performClick()
        mainClock.advanceTimeBy(UNSEEN_AFTER_MS + 1_000)
        waitForIdle()
        assertEquals(0, count("Resend this reply"))
    }

    @Test
    fun theRunningReplyStillSaysSoWithAPromptQueuedUnderIt() = runComposeUiTest {
        val store = seamPane(
            RUNNING,
            ServerMsg.ConvoTurn(
                PANE_ID,
                listOf(Turn("q-1", "assistant", null, listOf(Block.Md("looking"), Block.Tool("Bash", "ls", 1, "done")))),
            ),
            ServerMsg.ConvoFacets(PANE_ID, Facets(queued = listOf(Queued(WORDS)))),
        )
        seamView(PORTRAIT, store)
        onNodeWithText("Working", useUnmergedTree = true).assertExists()
    }

    @Test
    fun stopSaysItCannotWhileTheConnectionIsDown() = runComposeUiTest {
        seamScreen(PORTRAIT) {
            CompositionLocalProvider(LocalConnectionStatus provides ConnectionStatus.Offline("gone", 1_000)) {
                ConversationView(seamPane(RUNNING), demoInfo(status = "working", converses = true), Modifier.fillMaxSize())
            }
        }
        onNodeWithContentDescription("Stop the running turn").assertIsNotEnabled()
    }

    @Test
    fun endedTasksNeitherHideWhatRunsNorLoseTheirOutput() = runComposeUiTest {
        seamView(
            PORTRAIT,
            seamPane(
                ServerMsg.ConvoTasks(PANE_ID, listOf(Task("b1", "shell", title = "cargo build", state = "ended"))),
                ServerMsg.ConvoFacets(PANE_ID, Facets(running = listOf(Running("r1", "agent", title = "Scout the repo")))),
            ),
        )
        assertTrue(count("Scout the repo") > 0, "an ended task hides what is running")
        onNodeWithContentDescription("Open the session details", substring = true).performClick()
        waitForIdle()
        onNodeWithContentDescription("Open cargo build").performClick()
        waitForIdle()
        assertTrue(RecordingIo.sent.any { it is ClientMsg.ConvoFollow && it.id == "b1" }, RecordingIo.sent.toString())
    }
}
