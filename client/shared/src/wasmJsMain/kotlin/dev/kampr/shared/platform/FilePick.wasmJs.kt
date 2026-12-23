package dev.kampr.shared.platform

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import kotlinx.browser.window
import kotlinx.coroutines.await
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import org.w3c.dom.events.Event
import kotlin.io.encoding.Base64
import kotlin.js.JsString
import kotlin.js.Promise

actual val filePickAvailable: Boolean = true

// The bytes come back as base64 because that is the only shape that crosses this boundary without
// a typed-array marshaller, and it is the shape the wire wants anyway. The input element is thrown
// away with the choice: a browser fires no event at all when a picker is dismissed, so an element
// left in the document is a listener that never runs again.
private fun jsPick(): Promise<JsString?> = js(
    """
    (function () {
      return new Promise(function (resolve) {
        var input = document.createElement('input');
        input.type = 'file';
        input.style.display = 'none';
        document.body.appendChild(input);
        var done = function (value) {
          if (input.parentNode) document.body.removeChild(input);
          resolve(value);
        };
        input.addEventListener('cancel', function () { done(null); });
        input.addEventListener('change', function () {
          var file = input.files && input.files[0];
          if (!file) return done(null);
          var reader = new FileReader();
          reader.onerror = function () { done(null); };
          reader.onload = function () {
            var bytes = new Uint8Array(reader.result), s = '';
            for (var i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
            done(JSON.stringify({ name: file.name, mime: file.type, b64: btoa(s) }));
          };
          reader.readAsArrayBuffer(file);
        });
        input.click();
      });
    })()
    """,
)

// **The `paste` event is the only way a page is given clipboard bytes without asking permission**,
// and it is the only one that treats a screenshot on the clipboard and a file copied in a file
// manager as the same thing — the first arrives as an item of kind `file` with no name, the second
// as an entry in `files` with one. `navigator.clipboard.read()` can reach the first, behind a
// permission prompt, and cannot reach the second at all.
//
// The listeners are installed once for the life of the page and take nothing of their own: each
// asks `pasteTarget` as the event happens, so a pane that came or went is never what one remembers.
//
// A file dropped on the page is the same hand-over by a different gesture. `dragover` has to be
// refused its default for a drop to fire at all, and a drop that is let through is the browser
// navigating away from Kampr to show the file — so both are taken whenever the drag carries files,
// wherever on the page it lands and whether or not anything there takes one.
//
// They are capture-phase listeners so that they see the event before Compose's own, and a paste
// loses its default **only** when it carried files — a file copied in a file manager also puts its
// name on the clipboard as text, and pasting that name into the reply box is not what the operator
// asked for. A paste's propagation is not stopped: a clipboard carrying both is still Compose's to read.
private var watching = false

internal actual fun watchPastes() {
    if (watching) return
    watching = true
    window.addEventListener("paste", { event ->
        if (carriesFiles(event) && !picturesItsWords(event)) pasteTarget()?.let { take -> takeFiles(event, take) }
    }, true)
    window.addEventListener("dragover", { event ->
        if (carriesFiles(event)) answerDrag(event, if (draggedOver(placeOf(event))) "copy" else "none")
    }, true)
    window.addEventListener("dragleave", { event -> if (leavesThePage(event)) dragLeft() }, true)
    window.addEventListener("drop", { event ->
        if (carriesFiles(event)) {
            event.preventDefault()
            droppedAt(placeOf(event))?.let { take -> takeFiles(event, take) }
        }
    }, true)
}

private fun takeFiles(event: Event, take: (PickedFile) -> Unit) {
    if (readFiles(event) { answer -> pickedFrom(answer)?.let(take) }) event.preventDefault()
}

private external interface Place : JsAny {
    val x: Double
    val y: Double
}

private fun placeOf(event: Event): Offset? = canvasPlace(event)?.let { Offset(it.x.toFloat(), it.y.toFloat()) }

// In the pixels Compose lays out in, which are the canvas's own: its box is in the page's, so the
// two together are the display's scale, the browser's zoom and whatever the page does to the canvas.
private fun canvasPlace(event: Event): Place? = js(
    """
    (function () {
      var canvas = null;
      event.composedPath().some(function (at) {
        canvas = at.tagName === 'CANVAS' ? at : at.querySelector && at.querySelector('canvas');
        return canvas;
      });
      var box = canvas && canvas.getBoundingClientRect();
      if (!box || !box.width || !box.height) return null;
      return {
        x: (event.clientX - box.left) * canvas.width / box.width,
        y: (event.clientY - box.top) * canvas.height / box.height
      };
    })()
    """,
)

private fun leavesThePage(event: Event): Boolean = js("!event.relatedTarget")

private fun carriesFiles(event: Event): Boolean = js(
    """
    (function () {
      var data = event.clipboardData || event.dataTransfer;
      return !!data && Array.prototype.indexOf.call(data.types, 'Files') >= 0;
    })()
    """,
)

// A spreadsheet's cells are copied with a picture of themselves, and it is the words that were
// meant. The browser names a picture nobody named `image.png`; a file so named is copied with that
// name as its words.
private fun picturesItsWords(event: Event): Boolean = js(
    """
    (function () {
      var data = event.clipboardData, words = data.getData('text/plain').trim();
      return !!words && data.files.length === 1 && data.files[0].name === 'image.png' &&
        words.split('/').pop() !== 'image.png';
    })()
    """,
)

// Compose answers every drag over its canvas with "move", and the last word is what the browser
// shows: a drag it says it will move is one the page cannot refuse.
private fun answerDrag(event: Event, effect: String) {
    js("(function () { event.preventDefault(); event.stopPropagation(); event.dataTransfer.dropEffect = effect; })()")
}

private fun readFiles(event: Event, done: (String) -> Unit): Boolean = js(
    """
    (function () {
      var items = (event.clipboardData || event.dataTransfer).items, files = [];
      for (var i = 0; i < items.length; i++) {
        var file = items[i].kind === 'file' ? items[i].getAsFile() : null;
        if (file) files.push(file);
      }
      files.forEach(function (file) {
        var reader = new FileReader();
        reader.onload = function () {
          var bytes = new Uint8Array(reader.result), s = '';
          for (var i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
          done(JSON.stringify({ name: file.name, mime: file.type, b64: btoa(s) }));
        };
        reader.readAsArrayBuffer(file);
      });
      return files.length > 0;
    })()
    """,
)

internal fun pickedFrom(answer: String): PickedFile? {
    val obj = runCatching { Json.parseToJsonElement(answer) as? JsonObject }.getOrNull() ?: return null
    fun field(key: String) = (obj[key] as? JsonPrimitive)?.contentOrNull
    val bytes = field("b64")?.let { runCatching { Base64.decode(it) }.getOrNull() } ?: return null
    return PickedFile(field("name")?.takeIf(String::isNotBlank), field("mime")?.takeIf(String::isNotBlank), bytes)
}

actual suspend fun pickFile(): PickedFile? {
    val answer = runCatching { jsPick().await<JsString?>() }.getOrNull()?.toString() ?: return null
    return pickedFrom(answer)
}

// The window listener above already sees every paste on the page, wherever the focus is, so there
// is nothing for a modifier to add here.
@Composable
actual fun Modifier.acceptsPastedFiles(): Modifier = this
