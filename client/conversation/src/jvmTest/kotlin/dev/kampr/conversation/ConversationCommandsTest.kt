package dev.kampr.conversation

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.ui.CommandDeck
import dev.kampr.shared.ui.LocalCommandDeck
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalMosaicCell
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private object LookingIo : PaneIo by RecordingIo {
    override val readOnly: Boolean get() = true
}

@OptIn(ExperimentalTestApi::class)
class ConversationCommandsTest {
    private fun ComposeUiTest.view(deck: CommandDeck, state: String, io: PaneIo = RecordingIo, cell: Boolean = false, status: ConnectionStatus = ConnectionStatus.Live("full")) {
        RecordingIo.sent.clear()
        seamScreen(PORTRAIT) {
            CompositionLocalProvider(LocalCommandDeck provides deck, LocalPaneIo provides io, LocalMosaicCell provides cell, LocalConnectionStatus provides status) {
                ConversationView(seamPane(ServerMsg.ConvoState(PANE_ID, state)), demoInfo(status = state, converses = true), Modifier.fillMaxSize())
            }
        }
        waitForIdle()
    }

    private fun ComposeUiTest.run(deck: CommandDeck, id: String): Boolean = runOnIdle { deck.run(id) }.also { waitForIdle() }

    @Test
    fun theRunningTurnIsStoppedTheReplyFocusedAndTheTranscriptSearched() = runComposeUiTest {
        val deck = CommandDeck()
        view(deck, "running")
        assertTrue(run(deck, "agent.stop"))
        assertEquals(listOf("interrupt"), RecordingIo.sent.filterIsInstance<ClientMsg.ConvoSteer>().map { it.steer })
        assertTrue(run(deck, "reply.focus"))
        onNodeWithContentDescription("Reply to", substring = true).assertIsFocused()
        assertTrue(run(deck, "pane.find"))
        onNodeWithContentDescription("Search the transcript").assertExists()
    }

    @Test
    fun nothingIsOfferedThatTheViewWouldRefuse() {
        runComposeUiTest {
            val deck = CommandDeck()
            view(deck, "idle")
            assertFalse(run(deck, "agent.stop"), "there is no turn to stop")
        }
        runComposeUiTest {
            val deck = CommandDeck()
            view(deck, "running", status = ConnectionStatus.Offline("gone", 1_000))
            assertFalse(run(deck, "agent.stop"), "a stop the connection cannot carry")
        }
        runComposeUiTest {
            val deck = CommandDeck()
            view(deck, "running", LookingIo)
            assertFalse(run(deck, "agent.stop"))
            assertFalse(run(deck, "reply.focus"))
            assertTrue(run(deck, "pane.find"), "reading is not writing")
        }
    }

    @Test
    fun aMosaicCellThatIsNotInFocusAnswersNoKey() = runComposeUiTest {
        val deck = CommandDeck()
        view(deck, "running", LookingIo, cell = true)
        for (id in listOf("agent.stop", "reply.focus", "pane.find")) assertFalse(run(deck, id), id)
    }
}
