package dev.kampr.shared

import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.PastedFiles
import dev.kampr.shared.platform.PickedFile
import dev.kampr.shared.platform.pickFile
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.await
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import kotlin.js.Promise
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlin.time.Duration.Companion.seconds

// A clipboard the harness owns. `DataTransfer` and `ClipboardEvent` are both constructible in
// Chromium, so a paste can be put in front of the listener without a real clipboard, a real
// permission or a real screenshot — which is the only way any of this is testable at all, because
// no headless browser has a clipboard to read.
//
// It is dispatched on `document.body` with `bubbles`, not on `window`, so what is measured is the
// listener seeing an event that started somewhere else on the page — which is every real paste,
// wherever the focus happens to be.
private fun pasteFiles(names: String, mime: String, body: String): Boolean = js(
    """
    (function () {
      var data = new DataTransfer();
      names.split(',').forEach(function (name) {
        data.items.add(new File([body + ':' + name], name, { type: mime }));
      });
      var event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
      return event.defaultPrevented;
    })()
    """,
)

private fun handOverEmpty(gesture: String): Unit = js(
    """
    {
      var data = new DataTransfer();
      data.items.add(new File([], gesture + '.txt', { type: 'text/plain' }));
      var event = gesture === 'drop'
        ? new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true })
        : new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
    }
    """,
)

// Stands in for the system's own chooser, which no test can answer.
private fun answerChooserWithEmpty(): Unit = js(
    """
    {
      var click = HTMLInputElement.prototype.click;
      HTMLInputElement.prototype.click = function () {
        HTMLInputElement.prototype.click = click;
        var data = new DataTransfer();
        data.items.add(new File([], 'picked.txt', { type: 'text/plain' }));
        this.files = data.files;
        this.dispatchEvent(new Event('change'));
      };
    }
    """,
)

// Real milliseconds, not the virtual ones `runTest` runs on: what has to elapse here is a
// browser finishing a `FileReader`, and no test scheduler can advance that.
private fun jsSettle(ms: Int): Promise<JsString?> = js(
    "new Promise(function (resolve) { setTimeout(function () { resolve(null); }, ms); })",
)

private suspend fun wait(ms: Int) {
    jsSettle(ms).await<JsString?>()
}

private fun pasteText(text: String): Boolean = js(
    """
    (function () {
      var data = new DataTransfer();
      data.setData('text/plain', text);
      var event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
      return event.defaultPrevented;
    })()
    """,
)

private fun pastePictureBeside(words: String): Boolean = js(
    """
    (function () {
      var data = new DataTransfer();
      data.items.add(new File(['pixels'], 'image.png', { type: 'image/png' }));
      data.setData('text/plain', words);
      var event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
      return event.defaultPrevented;
    })()
    """,
)

private fun dropFile(name: String): Boolean = js(
    """
    (function () {
      var data = new DataTransfer();
      data.items.add(new File(['dropped'], name, { type: 'text/plain' }));
      var took = ['dragover', 'drop'].map(function (type) {
        var event = new DragEvent(type, { dataTransfer: data, bubbles: true, cancelable: true });
        document.body.dispatchEvent(event);
        return event.defaultPrevented;
      });
      return took[0] && took[1];
    })()
    """,
)

private const val READ_MS = 120

// The panes on screen, in the order they were laid out; each with whether a paste may land on it.
private class Panes(scope: TestScope, keyed: Boolean) {
    var shown by mutableStateOf(emptyList<Pair<String, Boolean>>())
    val got = mutableListOf<Pair<String, PickedFile>>()
    var busy: CompletableDeferred<Unit>? = null
    var covered by mutableStateOf(emptySet<String>())
    private val page = HandDrivenPage(scope) {
        shown.forEachIndexed { at, (name, takes) ->
            key(if (keyed) name else at) {
                PastedFiles(takes, name in covered) {
                    got += name to it
                    busy?.await()
                }
            }
        }
    }

    fun settle() = page.settle()

    fun show(vararg panes: Pair<String, Boolean>) {
        shown = panes.toList()
        settle()
    }

    suspend fun arrived(): List<String> {
        wait(READ_MS)
        settle()
        return got.map { (pane, file) -> "$pane ${file.name}" }.also { got.clear() }
    }

    fun close() = page.close()
}

// A screenshot taken with the system's own tool is on the clipboard and nowhere else. These are
// the surfaces' own `PastedFiles` over a real page, a real `paste` event and a real `drop`.
class BrowserPasteTest {
    private fun onAPage(keyed: Boolean = true, block: suspend Panes.() -> Unit) = runTest(timeout = 30.seconds) {
        val panes = Panes(this, keyed)
        try {
            panes.block()
        } finally {
            panes.close()
        }
    }

    @Test
    fun aFileOnTheClipboardArrivesWithItsNameItsTypeAndItsBytes() = onAPage {
        show("a" to true)
        assertTrue(
            pasteFiles("shot.png", "image/png", "one"),
            "a paste carrying a file was left for the text field to insert its name",
        )
        wait(READ_MS)
        settle()
        val file = got.single().second
        assertEquals("shot.png", file.name)
        assertEquals("image/png", file.mime)
        assertEquals("one:shot.png", file.bytes.decodeToString())
    }

    // Taking every paste would mean an operator could no longer paste a command into the reply box.
    @Test
    fun aClipboardWithNoFileOnItIsLeftAloneAndTheNextOneWithAFileIsNot() = onAPage {
        show("a" to true)
        assertFalse(
            pasteText("cargo test --workspace"),
            "a paste of ordinary text was taken away from the reply box",
        )
        assertTrue(pasteFiles("later.txt", "text/plain", "two"))
        assertEquals(listOf("a later.txt"), arrived())
    }

    @Test
    fun aSpreadsheetsCellsArePastedAsWordsAndAFileBesideItsOwnNameAsAFile() = onAPage {
        show("a" to true)
        assertFalse(pastePictureBeside("one\ttwo"), "the picture was taken over the words it is of")
        assertTrue(pastePictureBeside("image.png"))
        assertEquals(listOf("a image.png"), arrived())
    }

    // Two files are two independent `FileReader`s, and the second is read while the pane is still
    // sending the first. The browser does not owe an order.
    @Test
    fun aFileThatArrivesWhileAnotherIsGoingIsKeptRatherThanDropped() = onAPage {
        show("a" to true)
        busy = CompletableDeferred()
        assertTrue(pasteFiles("a.png,b.png", "image/png", "three"))
        wait(READ_MS)
        settle()
        assertEquals(1, got.size, "the second went before the first had")
        busy!!.complete(Unit)
        assertEquals(setOf("a a.png", "a b.png"), arrived().toSet())
    }

    // The report: every paste after a sidebar switch went to the pane switched away from. A switch
    // is a new pane in the same place, or one composed afresh.
    @Test
    fun aPasteAfterASwitchInPlaceGoesToThePaneOnScreen() = onAPage(keyed = false) { eachTakesItsOwn() }

    @Test
    fun aPasteAfterASwitchToAFreshPaneGoesToIt() = onAPage { eachTakesItsOwn() }

    private suspend fun Panes.eachTakesItsOwn() {
        for (pane in listOf("a", "b", "a", "c")) {
            show(pane to true)
            assertTrue(pasteFiles("x.png", "image/png", "four"))
            assertEquals(listOf("$pane x.png"), arrived())
            assertTrue(dropFile("y.txt"), "the browser was left to open the file over Kampr")
            assertEquals(listOf("$pane y.txt"), arrived())
        }
    }

    // The other report: after a mosaic no paste arrived anywhere until a reload.
    @Test
    fun aPasteInAMosaicGoesToTheFocusedCellAndOneAfterItStillArrives() = onAPage {
        val cells = listOf("a", "b", "c")
        for (focused in listOf("c", "a", "b", "a", "c")) {
            show(*cells.map { it to (it == focused) }.toTypedArray())
            assertTrue(pasteFiles("x.png", "image/png", "five"))
            assertEquals(listOf("$focused x.png"), arrived())
        }
        show("b" to true)
        assertTrue(dropFile("y.txt"))
        assertEquals(listOf("b y.txt"), arrived())
    }

    // A pane on its way out is composed beside the one that replaced it.
    @Test
    fun aPaneThatLeavesAfterTheNextCameTakesNothingWithIt() = onAPage {
        show("b" to true)
        show("a" to true, "b" to true)
        show("a" to true)
        assertTrue(pasteFiles("x.png", "image/png", "six"))
        assertEquals(listOf("a x.png"), arrived())
    }

    @Test
    fun aFileReadAcrossASwitchInPlaceIsNotHandedToTheNextPane() = onAPage(keyed = false) { readAcrossASwitch() }

    @Test
    fun aFileReadAcrossASwitchToAFreshPaneIsNotHandedToIt() = onAPage { readAcrossASwitch() }

    private suspend fun Panes.readAcrossASwitch() {
        show("a" to true)
        assertTrue(pasteFiles("x.png", "image/png", "seven"))
        show("b" to true)
        assertFalse("b x.png" in arrived(), "a file pasted at one pane was handed to the next")
    }

    @Test
    fun aFilePastedWithNoPaneToTakeItIsNotHeldForTheNext() = onAPage {
        show("a" to true)
        show("a" to false)
        assertFalse(pasteFiles("x.png", "image/png", "eight"), "a paste nothing takes was swallowed")
        assertTrue(dropFile("y.txt"), "the browser was left to open the file over Kampr")
        wait(READ_MS)
        show("b" to true)
        assertEquals(emptyList(), arrived())
    }

    // The surface beside it is not what the sheet was over, and is not where the paste was meant.
    @Test
    fun aPasteAtACoveredPaneIsNeitherItsNorItsNeighbours() = onAPage {
        show("a" to true, "b" to true)
        covered = setOf("b")
        settle()
        assertFalse(pasteFiles("x.png", "image/png", "ten"), "a paste nothing takes was swallowed")
        assertTrue(dropFile("y.txt"), "the browser was left to open the file over Kampr")
        assertEquals(emptyList(), arrived())
        covered = emptySet()
        settle()
        assertTrue(pasteFiles("x.png", "image/png", "eleven"))
        assertEquals(listOf("b x.png"), arrived())
    }

    // Covering a pane is not letting go of what it had already been given.
    @Test
    fun aFilePastedBeforeTheSheetCameUpStillArrives() = onAPage {
        show("a" to true)
        assertTrue(pasteFiles("x.png", "image/png", "twelve"))
        covered = setOf("a")
        settle()
        assertEquals(listOf("a x.png"), arrived())
    }

    // A sheet with a place of its own for files, over a pane that has stood down.
    @Test
    fun aSheetThatTakesFilesTakesThemOverACoveredPane() = onAPage {
        covered = setOf("pane")
        show("pane" to true, "sheet" to true)
        assertTrue(pasteFiles("x.png", "image/png", "thirteen"))
        assertEquals(listOf("sheet x.png"), arrived())
    }

    @Test
    fun aFileIsFinishedByTheCellItWasPastedAtAfterTheFocusMovesOn() = onAPage {
        show("a" to true, "b" to false)
        busy = CompletableDeferred()
        assertTrue(pasteFiles("x.png,y.png", "image/png", "nine"))
        wait(READ_MS)
        settle()
        show("a" to false, "b" to true)
        busy!!.complete(Unit)
        assertEquals(setOf("a x.png", "a y.png"), arrived().toSet())
    }

    // Whether to send it is the surface's to say, out loud: a file dropped here is one nobody is told
    // about.
    @Test
    fun anEmptyFileArrivesByEveryGesture() = onAPage {
        show("a" to true)
        for (gesture in listOf("paste", "drop")) {
            handOverEmpty(gesture)
            wait(READ_MS)
            settle()
            assertEquals(listOf("$gesture.txt" to 0), got.map { (_, file) -> file.name to file.bytes.size })
            got.clear()
        }
        answerChooserWithEmpty()
        val picked = pickFile()
        assertEquals("picked.txt" to 0, picked?.let { it.name to it.bytes.size })
    }
}
