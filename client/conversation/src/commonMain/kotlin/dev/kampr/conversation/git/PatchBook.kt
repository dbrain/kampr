package dev.kampr.conversation.git

import androidx.compose.runtime.Stable
import androidx.compose.runtime.mutableStateMapOf
import dev.kampr.conversation.diff.Gap
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.WholeFile
import dev.kampr.conversation.diff.gapsOf
import dev.kampr.conversation.diff.openGaps
import dev.kampr.conversation.diff.openMore
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

private const val AT_ONCE = 4

// Every file's patch, read as the file comes on screen and again when the repository is.
@Stable
class PatchBook(private val source: PatchSource) {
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
        val next = turns.withPermit { source.patch(entry, ignoreSpace) }
        val held = patches[entry.id] as? Patched.Ready
        if (held != null && next is Patched.Ready && held.body == next.body && held.text == next.text && held.note == next.note) return
        wholes.remove(entry.id)
        opened.remove(entry.id)
        patches[entry.id] = next
    }

    // False where the file could not be read.
    suspend fun open(entry: GitEntry, at: Int): Boolean {
        val ready = patches[entry.id] as? Patched.Ready ?: return false
        val file = wholes[entry.id] ?: source.whole(entry) ?: return false
        if (patches[entry.id] !== ready) return false
        wholes[entry.id] = file
        val gap = gapsOf(ready.rows, file).firstOrNull { it.at == at } ?: return false
        val done = opened[entry.id].orEmpty()
        opened[entry.id] = done + (at to openMore(gap, done[at] ?: 0))
        return true
    }
}
