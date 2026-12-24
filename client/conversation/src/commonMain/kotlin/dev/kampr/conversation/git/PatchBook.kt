package dev.kampr.conversation.git

import androidx.compose.runtime.Stable
import androidx.compose.runtime.mutableStateMapOf
import dev.kampr.conversation.diff.Gap
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.WholeFile
import dev.kampr.conversation.diff.againstOurs
import dev.kampr.conversation.diff.gapsOf
import dev.kampr.conversation.diff.openGaps
import dev.kampr.conversation.diff.openMore
import dev.kampr.conversation.diff.parsePatch
import dev.kampr.conversation.files.browseFailure
import dev.kampr.conversation.files.filePatch
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.fileAttachmentId
import dev.kampr.shared.net.showAttachmentId
import dev.kampr.shared.net.stagedAttachmentId
import dev.kampr.shared.net.unstagedAttachmentId
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.ui.PaneIo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

private const val AT_ONCE = 4
private const val NOT_IGNORED = "Whitespace is shown here: it is all that changed, or this machine's Kampr cannot leave it out yet."

sealed interface Patched {
    data class Failed(val reason: String) : Patched

    // `text` is git's own patch and null where no part of the file can be staged by itself: git was
    // asked to leave something out of it, or never made one.
    class Ready(val body: String, val text: String?, val from: String? = null, val note: String? = null) : Patched {
        val rows: List<PatchRow> = parsePatch(body)
    }
}

// Every file's patch, read as the file comes on screen and again when the repository is.
@Stable
class PatchBook(private val io: PaneIo, private val anchor: String) {
    private val patches = mutableStateMapOf<String, Patched>()
    private val wholes = mutableStateMapOf<String, WholeFile>()
    private val opened = mutableStateMapOf<String, Map<Int, Int>>()
    private val turns = Semaphore(AT_ONCE)

    fun of(entry: GitEntry): Patched? = patches[entry.id]

    fun rows(entry: GitEntry): List<PatchRow> = (patches[entry.id] as? Patched.Ready)?.let { openGaps(it.rows, wholes[entry.id], opened[entry.id].orEmpty()) }.orEmpty()

    // What is still shut of each gap.
    fun gaps(entry: GitEntry): List<Gap> {
        val ready = patches[entry.id] as? Patched.Ready ?: return emptyList()
        if (entry.area == Area.Untracked || entry.area == Area.Conflicted || ready.body.isEmpty()) return emptyList()
        val done = opened[entry.id].orEmpty()
        return gapsOf(ready.rows, wholes[entry.id]).map { gap -> gap.copy(size = gap.size?.let { (it - (done[gap.at] ?: 0)).coerceAtLeast(0) }) }
    }

    suspend fun read(entry: GitEntry, ignoreSpace: Boolean) {
        val next = turns.withPermit { fetch(entry, ignoreSpace) }
        val held = patches[entry.id] as? Patched.Ready
        if (held != null && next is Patched.Ready && held.body == next.body && held.text == next.text && held.note == next.note) return
        wholes.remove(entry.id)
        opened.remove(entry.id)
        patches[entry.id] = next
    }

    private suspend fun fetch(entry: GitEntry, ignoreSpace: Boolean): Patched = when (entry.area) {
        Area.Untracked -> text(fileAttachmentId(entry.change.abs)) { Patched.Ready(addedWhole(it), null) }
        Area.Staged -> patch({ stagedAttachmentId(entry.change.abs, it) }, ignoreSpace, whole = true)
        Area.Unstaged -> patch({ unstagedAttachmentId(entry.change.abs, it) }, ignoreSpace, whole = true)
        Area.Conflicted -> patch({ unstagedAttachmentId(entry.change.abs, it) }, ignoreSpace, whole = false)
    }

    private suspend fun patch(id: (Boolean) -> String, ignoreSpace: Boolean, whole: Boolean): Patched {
        fun ready(text: String, some: Boolean, note: String? = null): Patched {
            val file = filePatch((if (whole) text else againstOurs(text)).split('\n'))
            return Patched.Ready(file.text.takeIf { it.startsWith("@@") }.orEmpty(), text.takeIf { some }, file.from, note)
        }
        if (!ignoreSpace) return text(id(false)) { ready(it, whole) }
        val without = text(id(true)) { ready(it, some = false) }
        return if (without is Patched.Ready) without else text(id(false)) { ready(it, whole, NOT_IGNORED) }
    }

    private suspend fun text(id: String, decode: (String) -> Patched): Patched = when (val got = io.attachment(anchor, id)) {
        is AttachmentBytes.Failed -> Patched.Failed(browseFailure(got))

        is AttachmentBytes.Ok -> withContext(Dispatchers.Default) {
            runCatching { got.bytes.decodeToString(throwOnInvalidSequence = true) }.getOrNull()?.takeIf { '\u0000' !in it }?.let(decode)
        } ?: Patched.Failed("Not text, so there are no lines to show.")
    }

    // False where the file could not be read.
    suspend fun open(entry: GitEntry, at: Int): Boolean {
        val ready = patches[entry.id] as? Patched.Ready ?: return false
        val file = wholes[entry.id] ?: whole(entry) ?: return false
        if (patches[entry.id] !== ready) return false
        wholes[entry.id] = file
        val gap = gapsOf(ready.rows, file).firstOrNull { it.at == at } ?: return false
        val done = opened[entry.id].orEmpty()
        opened[entry.id] = done + (at to openMore(gap, done[at] ?: 0))
        return true
    }

    // The index has no path of its own to ask for, and the lines between its hunks are the last
    // commit's.
    private suspend fun whole(entry: GitEntry): WholeFile? {
        val staged = entry.area == Area.Staged
        val id = if (staged) showAttachmentId(entry.change.abs, "HEAD") else fileAttachmentId(entry.change.abs)
        val got = io.attachment(anchor, id) as? AttachmentBytes.Ok ?: return null
        return WholeFile(if (staged) ReviewSide.Old else ReviewSide.New, got.bytes.decodeToString().removeSuffix("\n").split('\n'))
    }
}

private fun addedWhole(text: String): String {
    if (text.isEmpty()) return ""
    val lines = text.removeSuffix("\n").split('\n')
    return lines.joinToString("\n", prefix = "@@ -0,0 +1,${lines.size} @@\n") { "+$it" }
}
