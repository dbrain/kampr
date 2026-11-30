package dev.kampr.conversation

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.EditKeys
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals

private const val REPLY = "Reply to claude"
private const val UP = "\u001b[A"
private const val GLYPH = "Take the queued messages back"
private val KEYS = EditKeys(back = "\u007f", left = "\u001b[D", right = "\u001b[C", newline = "\n")
private val QUEUE = ServerMsg.ConvoFacets(PANE_ID, Facets(queued = listOf(Queued("sent too soon"))))
private val EMPTY_BOX = ServerMsg.ConvoComposer(PANE_ID, "", "\u0003", 0, KEYS)

@OptIn(ExperimentalTestApi::class)
class TakeBackTest {
    private val typed get() = RecordingIo.sent.filterIsInstance<ClientMsg.InputText>().map { it.text }

    private fun ComposeUiTest.box() = onNodeWithContentDescription(REPLY).fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    private fun ComposeUiTest.up() {
        onNodeWithContentDescription(REPLY).requestFocus()
        onNodeWithContentDescription(REPLY).performKeyInput { pressKey(Key.DirectionUp) }
        waitForIdle()
    }

    private fun terminal(vararg frames: ServerMsg): PaneState {
        RecordingIo.sent.clear()
        return seamPane(EMPTY_BOX, *frames, abilities = Abilities())
    }

    // #712: Claude's own Up takes its whole queue back into the box, and the box is this one.
    @Test
    fun upInAnEmptyBoxTakesClaudesQueueBack() = runComposeUiTest {
        RecordingIo.sent.clear()
        val store = seamStore(EMPTY_BOX, QUEUE, abilities = Abilities())
        seamView(PORTRAIT, store.pane(PANE_ID))
        up()
        up()
        assertEquals(listOf(UP), typed, "a second Up before the queue has moved is Claude's history")
        store.accept(ServerMsg.ConvoFacets(PANE_ID, Facets()))
        store.accept(ServerMsg.ConvoComposer(PANE_ID, "sent too soon", "\u0003", 13, KEYS))
        waitForIdle()
        assertEquals("sent too soon", box())
    }

    @Test
    fun theQueuedCardTakesItBackToo() = runComposeUiTest {
        seamView(PORTRAIT, terminal(QUEUE))
        onNodeWithContentDescription(GLYPH).performClick()
        waitForIdle()
        assertEquals(listOf(UP), typed)
    }

    @Test
    fun upIsTheBoxsOwnWhereNothingCanBeHadBack() {
        val cases = listOf(
            "nothing queued" to { terminal() },
            "a pane whose box is not read" to {
                RecordingIo.sent.clear()
                seamPane(QUEUE, abilities = Abilities())
            },
        )
        for ((what, pane) in cases) {
            runComposeUiTest {
                seamView(PORTRAIT, pane())
                up()
                assertEquals(emptyList(), typed, what)
                assertEquals(0, onAllNodesWithContentDescription(GLYPH).fetchSemanticsNodes().size, what)
            }
        }
    }

    @Test
    fun upInABoxWithWordsInItIsTheCarets() = runComposeUiTest {
        seamView(PORTRAIT, terminal(QUEUE))
        onNodeWithContentDescription(REPLY).performTextInput("half")
        waitForIdle()
        RecordingIo.sent.clear()
        up()
        assertEquals(emptyList(), typed)
    }

    @Test
    fun upTakesTheNewestQueuedMessageBackWhereTheSourceDoes() = runComposeUiTest {
        RecordingIo.sent.clear()
        val store = seamStore(ServerMsg.ConvoState(PANE_ID, "running"))
        val pane = store.pane(PANE_ID)
        seamView(PORTRAIT, pane)
        for (words in listOf("the first", "the second")) {
            onNodeWithContentDescription(REPLY).performTextInput(words)
            onNodeWithContentDescription("Queue this reply", substring = true).performClick()
            waitForIdle()
        }
        val second = requireNotNull(RecordingIo.sent.filterIsInstance<ClientMsg.InputText>().last().id)
        up()
        assertEquals(listOf(ClientMsg.InputUnqueue(PANE_ID, second)), RecordingIo.sent.filterIsInstance<ClientMsg.InputUnqueue>())
        assertEquals("", box(), "it may still be read")
        store.accept(ServerMsg.ConvoInput(PANE_ID, second, "withdrawn"))
        waitForIdle()
        assertEquals("the second", box())
    }

    @Test
    fun upTakesBackAReplyThatNeverLeft() = runComposeUiTest {
        val pane = terminal()
        pane.sends.sent("never left", pane.turns, emptyList(), delivered = false, at = SEAM_NOW)
        seamView(PORTRAIT, pane)
        up()
        assertEquals("never left", box())
        assertEquals(0, pane.sends.all.size)
        assertEquals(emptyList(), typed)
    }
}
