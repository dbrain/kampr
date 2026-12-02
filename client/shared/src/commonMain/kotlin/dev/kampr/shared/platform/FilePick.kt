package dev.kampr.shared.platform

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import dev.kampr.shared.net.UploadSource
import dev.kampr.shared.ui.Claims
import kotlinx.coroutines.channels.Channel

// What the operator chose to hand the agent. `name` is a hint at the stem and nothing more — the
// node owns the directory it writes to and derives the extension from the bytes, because an
// extension the sender chose is an extension the sender chose.
class PickedFile(val name: String?, val mime: String?, val bytes: ByteArray)

// Absent rather than present-and-failing: a platform with no picker draws no attach button.
expect val filePickAvailable: Boolean

// Null is "nothing was chosen", which is what backing out of a system picker means and is not a
// failure to report.
expect suspend fun pickFile(): PickedFile?

// A file to send into a folder on the node, read as it is sent rather than loaded first: it may
// be larger than this device can hold in memory. Null is "nothing was chosen".
expect suspend fun pickUpload(): UploadSource?

// A file the operator *pasted*, which is a different gesture from the one the attach button
// serves and — in a browser, where the clipboard is the only path between a screenshot tool and
// this page — the one that was missing. Starts whatever on this platform hears a paste, once.
internal expect fun watchPastes()

internal val pasteTargets = Claims<FileTaker>()

// Who a paste happening now is for, or null when nothing on screen takes one. Asked while the
// paste is happening: its bytes are read later, and the pane on screen by then may be another.
internal fun pasteTarget(): ((PickedFile) -> Unit)? = pasteTargets.holder?.takeIf { !it.covered() }?.take?.invoke()

// Takes pastes for as long as it is composed and enabled, and finishes the ones it took for as
// long as it is composed. Files arrive one at a time: several in one clipboard are several calls.
// Something over the surface refuses what would have come to it, rather than passing it on to the
// surface beside it.
@Composable
fun PastedFiles(
    enabled: Boolean,
    covered: Boolean = false,
    area: DropArea? = null,
    drops: Boolean = enabled,
    onFile: suspend (PickedFile) -> Unit,
) {
    val handler by rememberUpdatedState(onFile)
    val under by rememberUpdatedState(covered)
    val taken = remember { Channel<suspend () -> Unit>(Channel.UNLIMITED) }
    LaunchedEffect(Unit) { for (handOver in taken) handOver() }
    val taker = remember(area) {
        FileTaker(area, { under }) {
            val then = handler
            val take: (PickedFile) -> Unit = { taken.trySend { then(it) } }
            take
        }
    }
    DisposableEffect(taker, enabled) {
        watchPastes()
        if (enabled) pasteTargets.take(taker)
        onDispose { pasteTargets.release(taker) }
    }
    DisposableEffect(taker, drops) {
        if (drops) area?.takers?.take(taker)
        onDispose { area?.takers?.release(taker) }
    }
}

// Where a pasted file is allowed to land. **Android has no page-wide paste event**: a clipboard
// image reaches an app only through the text field the operator pasted into, which is why this is
// a modifier rather than a listener — and only through a `BasicTextField` built on a
// `TextFieldState`, because the older one refuses `commitContent` outright and declares no content
// types for a keyboard to offer (#368). Everywhere else the browser or the desktop already decides
// where a paste goes, and this is the identity it should be.
@Composable
expect fun Modifier.acceptsPastedFiles(): Modifier
