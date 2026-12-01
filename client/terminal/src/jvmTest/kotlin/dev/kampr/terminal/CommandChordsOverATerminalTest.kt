package dev.kampr.terminal

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.KeyInjectionScope
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.withKeyDown
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.CommandDeck
import dev.kampr.shared.ui.CommandHook
import dev.kampr.shared.ui.PaletteHost
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.commandOf
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.terminal.input.FieldTextInput
import dev.kampr.terminal.input.InputSink
import dev.kampr.terminal.input.Latches
import kotlin.test.Test
import kotlin.test.assertEquals

private const val INPUT = "pane-input"
private const val PANE = "01JKAMPRNODE0000000000000/w1:p1"

@OptIn(ExperimentalTestApi::class)
class CommandChordsOverATerminalTest {
    private class Pty : PaneIo {
        val sent = StringBuilder()
        override fun send(msg: ClientMsg) {
            if (msg is ClientMsg.InputText) sent.append(msg.text)
        }
        override fun prefs(paneId: String) = PanePrefs()
    }

    private val ran = mutableListOf<String>()

    private fun ComposeUiTest.terminal(deck: CommandDeck, finds: Boolean): Pty {
        val io = Pty()
        val sink = InputSink(PANE, io, Latches(), null)
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone)) {
                PaletteHost({ emptyList() }, {}, deck = deck) {
                    CommandHook("pane.find", finds) { ran += "find" }
                    val session = remember { PaneSession(PANE).also { it.openKeyboard() } }
                    FieldTextInput(session, sink, enabled = true, onChord = {}, modifier = Modifier.testTag(INPUT))
                }
            }
        }
        waitForIdle()
        return io
    }

    private fun KeyInjectionScope.ctrl(key: Key, shift: Boolean = false) = withKeyDown(Key.CtrlLeft) {
        if (shift) withKeyDown(Key.ShiftLeft) { pressKey(key) } else pressKey(key)
    }

    private fun ComposeUiTest.press(key: Key, shift: Boolean = false) {
        onNodeWithTag(INPUT).performKeyInput { ctrl(key, shift) }
        waitForIdle()
    }

    @Test
    fun aShellsOwnKeysStillReachIt() = runComposeUiTest {
        val io = terminal(CommandDeck(), finds = true)
        for (key in listOf(Key.C, Key.D, Key.F, Key.R, Key.Z)) press(key)
        onNodeWithTag(INPUT).performKeyInput { withKeyDown(Key.AltLeft) { pressKey(Key.B) } }
        assertEquals("\u0003\u0004\u0006\u0012\u001a\u001bb", io.sent.toString())
        assertEquals(emptyList(), ran)
    }

    @Test
    fun aCommandsChordRunsItAndTheProgramNeverSeesIt() = runComposeUiTest {
        val io = terminal(CommandDeck(), finds = true)
        press(Key.F, shift = true)
        assertEquals(listOf("find"), ran)
        assertEquals("", io.sent.toString())
    }

    @Test
    fun aCommandWithNothingToDoLeavesItsChordToTheProgram() = runComposeUiTest {
        val io = terminal(CommandDeck(), finds = false)
        press(Key.F, shift = true)
        assertEquals("\u0006", io.sent.toString())
    }

    @Test
    fun ctrlKIsThePalettesUntilItIsMovedOffIt() = runComposeUiTest {
        val deck = CommandDeck()
        val io = terminal(deck, finds = false)
        press(Key.K)
        assertEquals("", deck.palette)
        assertEquals("", io.sent.toString())
        runOnIdle {
            deck.palette = null
            deck.keys.clear(commandOf("go.anything")!!)
        }
        waitForIdle()
        onNodeWithTag(INPUT).requestFocus()
        press(Key.K)
        assertEquals(null, deck.palette)
        assertEquals("\u000b", io.sent.toString())
    }
}
