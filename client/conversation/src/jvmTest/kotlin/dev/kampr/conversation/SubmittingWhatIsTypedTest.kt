package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.Action
import dev.kampr.shared.wire.ArgSpec
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Control
import dev.kampr.shared.wire.PendingField
import dev.kampr.shared.wire.PendingOption
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals

private const val REPLY = "Reply to claude"

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.show(content: @Composable () -> Unit) {
    setContent {
        CompositionLocalProvider(
            LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
            LocalSafeArea provides SafeArea(top = 0.dp, bottom = 0.dp),
            LocalHardKeyboard provides true,
        ) { Box(Modifier.size(420.dp, 900.dp)) { content() } }
    }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
class SubmittingWhatIsTypedTest {
    @Test
    fun aReplyIsSentAsTyped() {
        for (press in listOf<ComposeUiTest.() -> Unit>(
            { typeAndReturn(REPLY, " tests") },
            { typeAndPress(REPLY, " tests", "Send this reply to claude") },
            { typeAndPress(REPLY, " tests", "Send this reply now, steering the running turn") },
        )) {
            runComposeUiTest {
                val sent = mutableListOf<String>()
                show { Composer("claude", enabled = true, onSend = { sent += it }, onSendNow = { sent += it }) }
                onNodeWithContentDescription(REPLY).requestFocus()
                onNodeWithContentDescription(REPLY).performTextInput("run the")
                press()
                assertEquals(listOf("run the tests"), sent)
            }
        }
    }

    @Test
    fun aReplyTypedIntoAnEmptyBoxIsSentByTheReturnBehindIt() = runComposeUiTest {
        val sent = mutableListOf<String>()
        show { Composer("claude", enabled = true, onSend = { sent += it }) }
        onNodeWithContentDescription(REPLY).requestFocus()
        typeAndReturn(REPLY, "yes")
        assertEquals(listOf("yes"), sent)
    }

    @Test
    fun anAnswerIsSentAsTyped() {
        val field = "Your answer: Other"
        for (press in listOf(field, "Send your answer")) {
            runComposeUiTest {
                val sent = mutableListOf<String>()
                show { PendingWords(PendingOption("1", "Other", text = true), true, { sent += it }, {}) }
                onNodeWithContentDescription(field).performTextInput("no")
                typeAndPress(field, "pe", press)
                assertEquals(listOf("nope"), sent, press)
            }
        }
    }

    @Test
    fun anAnswerTypedIntoAnEmptyBoxIsSent() = runComposeUiTest {
        val field = "Your answer: Other"
        val sent = mutableListOf<String>()
        show { PendingWords(PendingOption("1", "Other", text = true), true, { sent += it }, {}) }
        typeAndPress(field, "nope")
        assertEquals(listOf("nope"), sent)
    }

    @Test
    fun aFormIsSentAsTyped() {
        val field = "Form field: name"
        for (press in listOf(field, "Send the form")) {
            runComposeUiTest {
                val sent = mutableListOf<String>()
                show { PendingForm(listOf(PendingField("name", required = true)), true, { sent += it.toString() }, {}) }
                onNodeWithContentDescription(field).performTextInput("a")
                typeAndPress(field, "bc", press)
                assertEquals(listOf("""{"name":"abc"}"""), sent, press)
            }
        }
    }

    @Test
    fun aControlsValueIsSetAsTyped() = runComposeUiTest {
        val pane = seamPane(ServerMsg.ConvoControls(PANE_ID, listOf(Control("budget", "Budget", "number"))))
        RecordingIo.sent.clear()
        seamScreen(PORTRAIT) { SessionSheet(pane, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        onNodeWithContentDescription("Change Budget").performClick()
        waitForIdle()
        typeAndPress("New value for Budget", "12")
        assertEquals(listOf("12"), RecordingIo.sent.filterIsInstance<ClientMsg.ConvoSet>().map { it.value.toString() })
    }

    @Test
    fun aCommandRunsWithItsArgumentsAsTyped() = runComposeUiTest {
        val pane = seamPane(ServerMsg.ConvoActions(PANE_ID, listOf(Action("rewind", "/rewind", null, listOf(ArgSpec("to_seq", "Message", false))))))
        RecordingIo.sent.clear()
        seamScreen(PORTRAIT) { SessionSheet(pane, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        onNodeWithContentDescription("Fill in /rewind").performClick()
        waitForIdle()
        val run = onNodeWithText("Run /rewind")
        typeAndPress("Message", "12", "Run /rewind")
        run.assertDoesNotExist()
        assertEquals(listOf("""{"to_seq":"12"}"""), RecordingIo.sent.filterIsInstance<ClientMsg.ConvoAct>().map { it.args.toString() })
    }
}
