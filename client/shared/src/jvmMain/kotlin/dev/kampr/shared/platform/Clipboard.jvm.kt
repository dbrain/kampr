package dev.kampr.shared.platform

import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import kotlinx.coroutines.CancellationException
import java.awt.GraphicsEnvironment
import java.awt.Toolkit
import java.awt.datatransfer.DataFlavor
import java.awt.datatransfer.StringSelection

// AWT throws for both of the ways there is nothing to paste — `UnsupportedFlavorException` when the
// clipboard holds something that is not text, `IllegalStateException` when another process has it
// open — and both of those are this function's null. A headless JVM has no clipboard at all.
actual suspend fun readClipboard(): Clipping? {
    if (GraphicsEnvironment.isHeadless()) return null
    val text = runCatching {
        Toolkit.getDefaultToolkit().systemClipboard.getData(DataFlavor.stringFlavor) as? String
    }.getOrNull()
    return text?.takeIf { it.isNotEmpty() }?.let(Clipping::Words)
}

@OptIn(ExperimentalComposeUiApi::class)
actual fun plainTextClip(text: String): ClipEntry = ClipEntry(StringSelection(text))

actual suspend fun writeClipboard(clipboard: Clipboard, text: String): Boolean = try {
    clipboard.setClipEntry(plainTextClip(text))
    true
} catch (cancelled: CancellationException) {
    throw cancelled
} catch (_: Exception) {
    false
}
