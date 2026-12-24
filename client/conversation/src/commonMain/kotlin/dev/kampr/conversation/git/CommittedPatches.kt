package dev.kampr.conversation.git

import dev.kampr.conversation.diff.WholeFile
import dev.kampr.conversation.files.CommitParts
import dev.kampr.conversation.files.FilePatch
import dev.kampr.conversation.files.splitCommit
import dev.kampr.conversation.files.textOf
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.showAttachmentId
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.ui.PaneIo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

// A file whose kind changed, to a link say, is two patches under one name: gone, and there again.
fun readParts(text: String): CommitParts = splitCommit(text).let { parts ->
    parts.copy(
        files = parts.files.groupBy { it.path }.values.map { same ->
            if (same.size == 1) same.single() else same.last().copy(text = same.joinToString("\n") { it.text }, status = "M")
        },
    )
}

// The files of one patch that came whole, a commit's or a branch's. `rev` is where they ended up, and
// `id` names the patch with and without whitespace.
class CommittedPatches(private val io: PaneIo, private val anchor: String, private val rev: String, private val id: (ignoreSpace: Boolean) -> String) : PatchSource {
    private var plain: Map<String, FilePatch> = emptyMap()
    private var spaceless: Map<String, FilePatch>? = null
    private val asking = Mutex()

    fun hold(parts: CommitParts) {
        plain = parts.files.associateBy { it.path }
        spaceless = null
    }

    override suspend fun patch(entry: GitEntry, ignoreSpace: Boolean): Patched {
        val without = if (ignoreSpace) withoutSpace()[entry.path] else null
        val file = without ?: plain[entry.path] ?: return Patched.Failed("The patch does not hold this file any more.")
        val note = NOT_IGNORED.takeIf { ignoreSpace && without == null }
        return withContext(Dispatchers.Default) { Patched.Ready(file.text.takeIf { it.startsWith("@@") }.orEmpty(), null, file.from, note) }
    }

    private suspend fun withoutSpace(): Map<String, FilePatch> = asking.withLock {
        spaceless ?: fetched().also { spaceless = it }
    }

    private suspend fun fetched(): Map<String, FilePatch> {
        val got = io.attachment(anchor, id(true)) as? AttachmentBytes.Ok ?: return emptyMap()
        return withContext(Dispatchers.Default) { textOf(got)?.let(::readParts)?.files?.associateBy { it.path }.orEmpty() }
    }

    override suspend fun whole(entry: GitEntry): WholeFile? {
        val got = io.attachment(anchor, showAttachmentId(entry.change.abs, rev)) as? AttachmentBytes.Ok ?: return null
        return WholeFile(ReviewSide.New, got.bytes.decodeToString().removeSuffix("\n").split('\n'))
    }
}
