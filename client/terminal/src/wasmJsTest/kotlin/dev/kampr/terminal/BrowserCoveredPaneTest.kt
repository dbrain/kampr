package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.terminal.guard.HeldSubmit
import dev.kampr.terminal.input.focusInput
import dev.kampr.terminal.view.TerminalView
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private fun handOver(gesture: String): Unit = js(
    """
    {
      var data = new DataTransfer();
      data.items.add(new File(['x'], gesture + '.txt', { type: 'text/plain' }));
      var event = gesture === 'drop'
        ? new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true })
        : new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
    }
    """,
)

private fun pasteTextAtTheInput(text: String): Unit = js(
    """
    {
      var data = new DataTransfer();
      data.setData('text/plain', text);
      globalThis.__kamprInput.el.dispatchEvent(new InputEvent('beforeinput', {
        inputType: 'insertFromPaste', dataTransfer: data, bubbles: true, cancelable: true,
      }));
    }
    """,
)

private class Heard : PaneIo {
    val files = mutableListOf<String?>()
    val typed = mutableListOf<String>()

    override fun send(msg: ClientMsg) {
        if (msg is ClientMsg.Paste) files += msg.name
        if (msg is ClientMsg.InputText) typed += msg.text
    }

    override fun prefs(paneId: String) = PanePrefs()
}

@OptIn(ExperimentalTestApi::class)
class BrowserCoveredPaneTest {
    private val io = Heard()
    private val session = PaneSession(BROWSER_PANE)
    private var sheet by mutableStateOf(false)

    // Real milliseconds between the frames: the bytes are read by the browser, on no test's clock.
    private suspend fun ComposeUiTest.settle() = repeat(6) {
        pause(40)
        frames(5)
    }

    private suspend fun ComposeUiTest.heard(): List<String?> {
        handOver("paste")
        handOver("drop")
        settle()
        return io.files.toList().also { io.files.clear() }
    }

    private val covers = listOf<Pair<String, (Boolean) -> Unit>>(
        "a sheet of the app's" to { sheet = it },
        "the zoom sheet" to { session.view.sheetOpen = it },
        "the grid's menu" to { session.view.menuAt = if (it) Offset(80f, 160f) else null },
        "the question before a command runs" to { session.confirm.held = if (it) HeldSubmit("rm -rf /", "it deletes", "rm -rf /\r", true) else null },
    )

    @Test
    fun whateverCoversThePaneKeepsItFromFilesAndFromWhatIsTyped() = runComposeUiTest {
        pretendDesk()
        mainClock.autoAdvance = false
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        val tokens = KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Phone))
        try {
            setContent {
                CompositionLocalProvider(LocalTokens provides tokens, LocalPaneIo provides io, LocalCovered provides sheet) {
                    Box(Modifier.size(DESK.first, DESK.second)) { TerminalView(shellPane(40, 3), session, io) }
                }
            }
            frames(30)
            for ((what, cover) in covers) {
                assertEquals(setOf("paste.txt", "drop.txt"), heard().toSet(), "with nothing over it, before $what")
                cover(true)
                settle()
                assertEquals(emptyList(), heard(), "under $what")
                assertFalse(inputFocused(), "the keyboard stayed the pane's under $what")
                io.typed.clear()
                pasteTextAtTheInput("words")
                assertEquals(emptyList(), io.typed.toList(), "typed at the pane under $what")
                cover(false)
                settle()
                assertTrue(inputFocused(), "the keyboard never came back after $what")
                pasteTextAtTheInput("words")
                assertEquals(1, io.typed.size, "nothing was typed after $what")
                io.typed.clear()
            }
        } finally {
            stopPretending()
            focusInput(false)
        }
    }
}
