package dev.kampr.shared.platform

import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.ClipEntry

sealed interface Clipping {
    data class Words(val text: String) : Clipping

    class File(val file: PickedFile) : Clipping
}

// Reading the clipboard is the one clipboard direction Compose has no common answer for.
// `ClipboardManager.getText` is deprecated and, on the web, returns null by construction — the
// browser's clipboard is async, so the synchronous actual there is a hard-coded null. `Clipboard`
// replaces it, but its `ClipEntry` is an `expect class` whose every accessor is platform-native, so
// there is nothing common to read out of it. Hence three actuals of our own.
//
// Words come first where the clipboard holds both: a spreadsheet puts a picture of the cells beside
// their text. Null is "there is nothing to paste", which is not a failure — but it is also what a
// refused browser permission looks like, so a caller must say so on screen rather than doing
// nothing and looking broken.
expect suspend fun readClipboard(): Clipping?

// A local rather than a direct call, because no test can rely on a system clipboard: the desktop's
// is AWT's and absent on a headless runner, and the browser's is behind a permission prompt.
val LocalClipboardRead = staticCompositionLocalOf<suspend () -> Clipping?> { { readClipboard() } }

// `Clipboard.setClipEntry` takes only a platform-native entry, and a string is one on none of them.
expect fun plainTextClip(text: String): ClipEntry
