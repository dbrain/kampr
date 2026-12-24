package dev.kampr.shared.platform

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

// Reading the primary clip is what raises Android's own "pasted from your clipboard" notice, so it
// happens on the press and never to decide whether to offer one — a Paste control that had to ask
// the clipboard whether to draw itself would accuse the app of reading it every time a pill opened.
//
// `coerceToText` rather than `text`: a URI or an intent copied from another app has a readable
// form, and it is the form that app put on the clipboard for pasting. Except a picture's, whose
// text is only its `content://` address.
actual suspend fun readClipboard(): Clipping? {
    val context = KamprAndroid.context ?: return null
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return null
    val clip = clipboard.primaryClip ?: return null
    val items = (0 until clip.itemCount).map(clip::getItemAt)
    val picture = items.firstNotNullOfOrNull { item ->
        item.uri?.takeIf { item.text.isNullOrEmpty() && context.contentResolver.getType(it)?.startsWith("image/") == true }
    }
    if (picture != null) return withContext(Dispatchers.IO) { read(context, picture) }?.let(Clipping::File)
    return items.firstNotNullOfOrNull { item -> item.coerceToText(context)?.toString()?.takeIf { it.isNotEmpty() } }
        ?.let(Clipping::Words)
}

actual fun plainTextClip(text: String): ClipEntry = ClipEntry(ClipData.newPlainText("Kampr", text))

actual suspend fun writeClipboard(clipboard: Clipboard, text: String): Boolean = try {
    clipboard.setClipEntry(plainTextClip(text))
    true
} catch (cancelled: CancellationException) {
    throw cancelled
} catch (_: Exception) {
    false
}
