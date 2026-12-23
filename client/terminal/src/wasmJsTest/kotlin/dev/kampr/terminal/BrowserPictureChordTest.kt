package dev.kampr.terminal

import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.terminal.input.focusInput
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val CTRL_V = "\u0016"

private fun pasteAtTheInput(text: String, picture: Boolean): Unit = js(
    """
    {
      var data = new DataTransfer();
      if (picture) data.items.add(new File(['pixels'], 'image.png', { type: 'image/png' }));
      if (text) data.setData('text/plain', text);
      globalThis.__kamprInput.el.dispatchEvent(
        new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
    }
    """,
)

// `mime` null is a clipboard whose read the operator refused.
private fun putOnTheClipboard(mime: String?, body: String): Unit = js(
    """
    {
      var item = { types: [mime], getType: async function () { return new Blob([body], { type: mime }); } };
      Object.defineProperty(navigator, 'clipboard', { configurable: true, value: {
        read: async function () {
          if (mime === null) throw new DOMException('no', 'NotAllowedError');
          return [item];
        },
        readText: async function () { return mime === 'text/plain' ? body : ''; },
      } });
    }
    """,
)

private fun takeTheClipboardBack(): Unit = js("{ delete navigator.clipboard; }")

private fun pretendMac(mac: Boolean): Unit = js(
    """
    {
      if (mac) Object.defineProperty(navigator, 'platform', { value: 'MacIntel', configurable: true });
      else delete navigator.platform;
    }
    """,
)

class BrowserPictureChordTest {
    private fun atAPane(takesPictures: Boolean = true, block: suspend StandingPane.() -> Unit) = runTest {
        val pane = StandingPane(takesPictures)
        try {
            pane.block()
        } finally {
            pane.leave()
        }
    }

    private fun ctrlV() = chordKey("v", ctrl = true, meta = false, shift = false)

    @Test
    fun ctrlVWithWordsOnTheClipboardIsStillItsByteAndSentOnce() = atAPane {
        assertTrue(ctrlV(), "the browser was never asked what is on the clipboard")
        pasteAtTheInput("words", picture = false)
        assertEquals(CTRL_V, typed())
        pause(100)
        assertEquals("", typed(), "sent twice")
    }

    @Test
    fun ctrlVTheBrowserAnswersNothingToIsItsByteAheadOfTheNextKey() = atAPane {
        ctrlV()
        chordKey("Enter", ctrl = false, meta = false, shift = false)
        assertEquals("$CTRL_V\r", typed())
        ctrlV()
        pause(100)
        assertEquals(CTRL_V, typed())
    }

    @Test
    fun ctrlVIsAtOnceItsByteWhereNoPictureIsWanted() = atAPane(takesPictures = false) {
        assertFalse(ctrlV())
        assertEquals(CTRL_V, typed())
    }

    @Test
    fun ctrlVOnAMacIsAtOnceItsByte() = atAPane {
        pretendMac(true)
        try {
            assertFalse(ctrlV())
            assertEquals(CTRL_V, typed())
        } finally {
            pretendMac(false)
        }
    }

    @OptIn(ExperimentalTestApi::class)
    private fun atATerminal(agent: String?, block: suspend ComposeUiTest.(Heard) -> Unit) = runComposeUiTest {
        pretendDesk()
        val io = Heard(agent)
        try {
            browserTerminal(shellPane(40, 3), PaneSession(BROWSER_PANE), DESK, io)
            settle()
            block(io)
        } finally {
            takeTheClipboardBack()
            stopPretending()
            focusInput(false)
        }
    }

    @OptIn(ExperimentalTestApi::class)
    private suspend fun ComposeUiTest.settle() = repeat(6) {
        pause(40)
        frames(5)
    }

    @Test
    fun ctrlVAtAnAgentHandsOverThePictureAndNoByte() = atATerminal("claude") { io ->
        ctrlV()
        pasteAtTheInput("", picture = true)
        settle()
        assertEquals(listOf<String?>("image.png"), io.files)
        assertEquals(emptyList(), io.typed)
    }

    @Test
    fun ctrlVAtAShellIsItsByte() = atATerminal(null) { io ->
        assertFalse(ctrlV())
        settle()
        assertEquals(listOf(CTRL_V), io.typed)
    }

    @Test
    fun ctrlShiftVPastesWhateverIsOnTheClipboard() = atATerminal(null) { io ->
        for ((mime, files, typed) in listOf<Triple<String?, List<String?>, List<String>>>(
            Triple("image/png", listOf("image.png"), emptyList()),
            Triple("text/plain", emptyList(), listOf("\u001b[200~body\u001b[201~")),
            Triple(null, emptyList(), emptyList()),
        )) {
            putOnTheClipboard(mime, "body")
            chordKey("V", ctrl = true, meta = false, shift = true)
            settle()
            assertEquals(files, io.files.toList(), "files for $mime")
            assertEquals(typed, io.typed.toList(), "typed for $mime")
            io.files.clear()
            io.typed.clear()
        }
    }
}
