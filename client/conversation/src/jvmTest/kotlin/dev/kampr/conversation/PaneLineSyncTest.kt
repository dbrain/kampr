package dev.kampr.conversation

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.conversation.files.HeldBytes
import dev.kampr.conversation.files.LocalHeldBytes
import dev.kampr.shared.model.ComposerMirror
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.PaneScreenDesktop
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.EditKeys
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals

private const val REPLY = "Reply to claude"
private val KEYS = EditKeys(back = "\u007f", left = "\u001b[D", right = "\u001b[C", newline = "\n")

private class Keys : PaneIo {
    val sent = mutableListOf<ClientMsg.InputText>()
    override fun send(msg: ClientMsg) {
        if (msg is ClientMsg.InputText) sent += msg
    }
    override fun prefs(paneId: String): PanePrefs = PanePrefs()

    val typed get() = sent.filter { it.pane == PANE_ID }.map { it.text }
}

// The reply box and the pane's own box are one line, kept so by typing the box's words into the
// pane once the box has been quiet rather than a key at a time, and by taking up only a line the
// desk changed. A harness redrawing the same words wrapped differently is neither.
@OptIn(ExperimentalTestApi::class)
class PaneLineSyncTest {
    private class Desk {
        val store = KamprStore().also { it.accept(ServerMsg.ConvoComposer(PANE_ID, null, "\u0003", 0, KEYS)) }
        val io = Keys()
        val view = mutableStateOf(PaneView.Conversation)

        fun hear(text: String, caret: Int = text.length) = store.accept(ServerMsg.ConvoComposer(PANE_ID, text, "\u0003", caret, KEYS))

        fun lose() = store.accept(ServerMsg.ConvoComposer(PANE_ID, null, null, null, null))
    }

    private fun desk(body: ComposeUiTest.(Desk) -> Unit) = runComposeUiTest {
        val desk = Desk()
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk),
                LocalConnectionStatus provides ConnectionStatus.Live("full"),
                LocalPaneIo provides desk.io,
                LocalHeldBytes provides HeldBytes(),
            ) {
                PaneScreenDesktop(
                    pane = desk.store.pane(PANE_ID),
                    info = demoInfo(),
                    view = desk.view.value,
                    surfaces = ConversationSurfaces(),
                    readOnly = false,
                    onView = {},
                )
            }
        }
        body(desk)
    }

    private fun ComposeUiTest.quiet() {
        mainClock.advanceTimeBy(ComposerMirror.SYNC_AFTER)
        waitForIdle()
    }

    private fun ComposeUiTest.reply(): String = onNodeWithContentDescription(REPLY).fetchSemanticsNode()
        .config[SemanticsProperties.EditableText].text

    @Test
    fun theBoxsWordsGoToThePaneOnceTheBoxIsQuiet() = desk { desk ->
        mainClock.autoAdvance = false
        onNodeWithContentDescription(REPLY).performTextInput("hel")
        mainClock.advanceTimeBy(200)
        onNodeWithContentDescription(REPLY).performTextInput("lo")
        mainClock.advanceTimeBy(200)
        assertEquals(emptyList(), desk.io.typed, "typed into the pane while the box was still being written in")
        mainClock.advanceTimeBy(ComposerMirror.SYNC_AFTER)
        assertEquals(listOf("hello"), desk.io.typed)
    }

    // A look at the terminal shows what was written here, however soon after it was written.
    @Test
    fun switchingToTheTerminalTypesWhatIsWaiting() = desk { desk ->
        mainClock.autoAdvance = false
        onNodeWithContentDescription(REPLY).performTextInput("hello")
        mainClock.advanceTimeBy(100)
        desk.view.value = PaneView.Terminal
        mainClock.advanceTimeBy(100)
        assertEquals(listOf("hello"), desk.io.typed)
    }

    @Test
    fun aReadingWrappedDifferentlyLeavesTheBoxAlone() = desk { desk ->
        onNodeWithContentDescription(REPLY).performTextInput("the old mill")
        quiet()
        assertEquals(listOf("the old mill"), desk.io.typed)
        Thread.sleep(ComposerMirror.QUIET + 100)
        runOnIdle { desk.hear("theold mill") }
        waitForIdle()
        assertEquals("the old mill", reply())
        onNodeWithContentDescription(REPLY).performTextInput("!")
        quiet()
        assertEquals(listOf("the old mill", "!"), desk.io.typed)
    }

    // Typed at the desk once this box has gone quiet, the line is the desk's.
    @Test
    fun aLineTheDeskChangedIsTakenUp() = desk { desk ->
        onNodeWithContentDescription(REPLY).performTextInput("push")
        quiet()
        Thread.sleep(ComposerMirror.HOLD + 100)
        runOnIdle { desk.hear("push it now") }
        waitForIdle()
        assertEquals("push it now", reply())
    }

    // A turn stopped before Claude wrote anything puts the prompt back in Claude's box (#700). The
    // reply box takes it up as the desk's line, once, whether the reading comes while the send's own
    // keys are still settling or after, and nothing is typed into the pane for it.
    @Test
    fun aPromptPutBackInTheBoxReturnsToTheReplyBoxOnce() {
        for (settling in listOf(false, true)) {
            desk { desk ->
                onNodeWithContentDescription(REPLY).performTextInput("any gaps")
                quiet()
                Thread.sleep(ComposerMirror.QUIET + 100)
                runOnIdle { desk.hear("any gaps") }
                waitForIdle()
                onNodeWithContentDescription("Send this reply to claude").performClick()
                waitForIdle()
                assertEquals(listOf("any gaps", "\r"), desk.io.typed, "settling=$settling")
                runOnIdle { desk.hear("") }
                if (!settling) Thread.sleep(ComposerMirror.QUIET + 300)
                runOnIdle { desk.hear("any gaps") }
                waitForIdle()
                Thread.sleep(ComposerMirror.QUIET + 300)
                mainClock.advanceTimeBy(ComposerMirror.HOLD)
                waitForIdle()
                assertEquals("any gaps", reply(), "settling=$settling")
                quiet()
                assertEquals(listOf("any gaps", "\r"), desk.io.typed, "settling=$settling")
            }
        }
    }

    // The send still drawn in Claude's box while its keys settle, then the box lost as the turn
    // starts: the reply box stays empty rather than offering the sent words back (2026-12-09).
    @Test
    fun theSentLineStillDrawnAsTheBoxGoesIsNotPutBack() = desk { desk ->
        onNodeWithContentDescription(REPLY).performTextInput("any gaps")
        quiet()
        Thread.sleep(ComposerMirror.QUIET + 100)
        runOnIdle { desk.hear("any gaps") }
        waitForIdle()
        onNodeWithContentDescription("Send this reply to claude").performClick()
        waitForIdle()
        runOnIdle { desk.hear("any gaps ") }
        runOnIdle { desk.lose() }
        waitForIdle()
        Thread.sleep(ComposerMirror.QUIET + 300)
        mainClock.advanceTimeBy(ComposerMirror.HOLD)
        waitForIdle()
        assertEquals("", reply())
        assertEquals(listOf("any gaps", "\r"), desk.io.typed)
    }
}
