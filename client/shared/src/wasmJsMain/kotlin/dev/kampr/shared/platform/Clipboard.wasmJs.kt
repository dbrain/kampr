package dev.kampr.shared.platform

import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.await
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlin.js.JsBoolean
import kotlin.js.JsString
import kotlin.js.Promise
import kotlin.js.toBoolean

// Asked only where the browser's own paste event cannot be had (`FilePick.wasmJs.kt`): a menu's
// Paste, and ctrl+shift+V, which Chromium delivers with every file left off (#728). The browser may
// confirm it over the page, so it can come back empty for a reason that is not an empty clipboard:
// a refusal, an insecure origin, or a gesture no longer live. The caller says so.
private fun jsRead(): Promise<JsString?> = js(
    """
    (async function () {
      var clipboard = navigator.clipboard;
      if (!clipboard) return null;
      var words = async function () {
        var text = clipboard.readText ? await clipboard.readText() : '';
        return text ? JSON.stringify({ text: text }) : null;
      };
      try {
        if (!clipboard.read) return await words();
        var items;
        try {
          items = await clipboard.read();
        } catch (refused) {
          return refused.name === 'NotAllowedError' ? null : await words();
        }
        var held = async function (wanted) {
          for (var i = 0; i < items.length; i++) {
            var type = items[i].types.find(wanted);
            var blob = type && await items[i].getType(type);
            if (blob && blob.size) return blob;
          }
          return null;
        };
        var text = await held(function (type) { return type === 'text/plain'; });
        if (text) return JSON.stringify({ text: await text.text() });
        var picture = await held(function (type) { return type.indexOf('image/') === 0; });
        if (!picture) return null;
        var bytes = new Uint8Array(await picture.arrayBuffer()), s = '';
        for (var i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
        var kind = picture.type.slice('image/'.length).split('+')[0];
        return JSON.stringify({ name: 'image.' + kind, mime: picture.type, b64: btoa(s) });
      } catch (unreadable) {
        return null;
      }
    })()
    """,
)

actual suspend fun readClipboard(): Clipping? {
    val answer = try {
        jsRead().await<JsString?>()?.toString()
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Throwable) {
        null
    } ?: return null
    return wordsFrom(answer)?.let(Clipping::Words) ?: pickedFrom(answer)?.let(Clipping::File)
}

private fun wordsFrom(answer: String): String? = ((Json.parseToJsonElement(answer) as? JsonObject)?.get("text") as? JsonPrimitive)?.contentOrNull

actual fun plainTextClip(text: String): ClipEntry = ClipEntry.withPlainText(text)

private fun jsWrite(text: String): Promise<JsBoolean> = js(
    """
    (navigator.clipboard && navigator.clipboard.writeText
      ? navigator.clipboard.writeText(text).then(function () { return true; }, function () { return false; })
      : Promise.resolve(false))
    """,
)

actual suspend fun writeClipboard(clipboard: Clipboard, text: String): Boolean = jsWrite(text).await<JsBoolean>().toBoolean()
