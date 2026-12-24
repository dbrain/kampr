package dev.kampr.conversation.git

import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.WholeFile
import dev.kampr.conversation.diff.againstOurs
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
import kotlinx.coroutines.withContext

internal const val NOT_IGNORED = "Whitespace is shown here: it is all that changed, or this machine's Kampr cannot leave it out yet."

sealed interface Patched {
    data class Failed(val reason: String) : Patched

    // `text` is git's own patch and null where no part of the file can be staged by itself: git was
    // asked to leave something out of it, or never made one.
    class Ready(val body: String, val text: String?, val from: String? = null, val note: String? = null) : Patched {
        val rows: List<PatchRow> = parsePatch(body)
    }
}

// Where a file's patch comes from, and the whole of the file its hidden lines are opened from.
interface PatchSource {
    suspend fun patch(entry: GitEntry, ignoreSpace: Boolean): Patched
    suspend fun whole(entry: GitEntry): WholeFile?
}

class WorktreePatches(private val io: PaneIo, private val anchor: String) : PatchSource {
    override suspend fun patch(entry: GitEntry, ignoreSpace: Boolean): Patched = when (entry.area) {
        Area.Untracked -> text(fileAttachmentId(entry.change.abs)) { Patched.Ready(addedWhole(it), null) }
        Area.Staged -> patch({ stagedAttachmentId(entry.change.abs, it) }, ignoreSpace, whole = true)
        Area.Unstaged -> patch({ unstagedAttachmentId(entry.change.abs, it) }, ignoreSpace, whole = true)
        Area.Conflicted -> patch({ unstagedAttachmentId(entry.change.abs, it) }, ignoreSpace, whole = false)
        Area.Committed -> error("a commit's patch is not the worktree's")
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

    // The index has no path of its own to ask for, and the lines between its hunks are the last
    // commit's.
    override suspend fun whole(entry: GitEntry): WholeFile? {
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
