package dev.kampr.conversation.git

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.parsePatch
import dev.kampr.conversation.files.textOf
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.branchAttachmentId
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.ui.DiffSpot
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.PullThread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

// Null where the thread is on no line, or on one the diff does not hold.
fun PullThread.spotIn(rows: List<PatchRow>): DiffSpot? {
    val last = line ?: return null
    val on = if (side == "old") ReviewSide.Old else ReviewSide.New
    if (rows.lineAt(on, last) == null) return null
    val first = from?.takeIf { it < last && rows.lineAt(on, it) != null } ?: last
    return DiffSpot(path, on, first, last)
}

// Where each thread's lines are in the diff of the whole branch, by its id. Empty until that is read.
@Composable
internal fun rememberSpots(place: FilesPlace.Pull, threads: List<PullThread>): Map<String, DiffSpot> {
    val io = LocalPaneIo.current
    val paths = if (place.base == null) emptySet() else threads.filter { it.line != null }.mapTo(HashSet()) { it.path }
    val rows by produceState(emptyMap<String, List<PatchRow>>(), io, place, paths) {
        if (paths.isEmpty()) return@produceState
        val got = io.attachment(place.anchor, branchAttachmentId(place.repo)) as? AttachmentBytes.Ok ?: return@produceState
        value = withContext(Dispatchers.Default) {
            textOf(got)?.let(::readParts)?.files.orEmpty().filter { it.path in paths }.associate { it.path to parsePatch(it.text) }
        }
    }
    return threads.mapNotNull { thread -> rows[thread.path]?.let(thread::spotIn)?.let { thread.id to it } }.toMap()
}
