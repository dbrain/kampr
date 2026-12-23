package dev.kampr.conversation.files

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.DiffCounts
import dev.kampr.conversation.diff.DiffHeader
import dev.kampr.conversation.diff.LayoutChoice
import dev.kampr.conversation.diff.ROOMY
import dev.kampr.conversation.diff.ReadPatch
import dev.kampr.conversation.diff.diffCounts
import dev.kampr.conversation.diff.patchRows
import dev.kampr.conversation.diff.rememberDiffLook
import dev.kampr.conversation.syntax.langOf
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.diffAttachmentId
import dev.kampr.shared.net.stagedAttachmentId
import dev.kampr.shared.net.unstagedAttachmentId
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalDiffLayout
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.Segmented
import dev.kampr.shared.ui.announce
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

enum class Side(val label: String) { All("All"), Staged("Staged"), Unstaged("Unstaged") }

class Patch(val side: Side, val text: String) {
    val counts: DiffCounts by lazy { diffCounts(text) }
}

// A switch only where there is a choice: with changes both in the index and beside it, all three
// differ. With only one kind, "all" is that kind, so it is shown once under its own name — and a
// node too old to answer `staged`/`unstaged` leaves the one diff it always had.
fun changeViews(all: String?, staged: String?, unstaged: String?): List<Patch> {
    val a = all?.takeIf { it.isNotBlank() }
    val s = staged?.takeIf { it.isNotBlank() }
    val u = unstaged?.takeIf { it.isNotBlank() }
    return when {
        s != null && u != null -> listOfNotNull(a?.let { Patch(Side.All, it) }, Patch(Side.Staged, s), Patch(Side.Unstaged, u))
        s != null -> listOf(Patch(Side.Staged, s))
        u != null -> listOf(Patch(Side.Unstaged, u))
        a != null -> listOf(Patch(Side.All, a))
        else -> emptyList()
    }
}

suspend fun fetchChanges(io: PaneIo, anchor: String, path: String): List<Patch> = coroutineScope {
    suspend fun text(id: String) = (io.attachment(anchor, id) as? AttachmentBytes.Ok)?.bytes?.decodeToString()
    val all = async { text(diffAttachmentId(path)) }
    val staged = async { text(stagedAttachmentId(path)) }
    val unstaged = async { text(unstagedAttachmentId(path)) }
    changeViews(all.await(), staged.await(), unstaged.await())
}

@Composable
fun ChangesView(path: String, patches: List<Patch>, modifier: Modifier) {
    val tokens = Kampr.tokens
    val layout = LocalDiffLayout.current
    var side by rememberSaveable(patches) { mutableIntStateOf(0) }
    val patch = patches[side.coerceAtMost(patches.lastIndex)]
    val file = remember(patch) { filePatch(patch.text.split('\n')) }
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val split = layout.split(maxWidth >= ROOMY)
        Column(Modifier.fillMaxSize()) {
            DisableSelection {
                if (patches.size > 1) {
                    Segmented(
                        patches.map { "${it.side.label} +${it.counts.added} −${it.counts.removed}" },
                        side,
                        { side = it },
                        Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 8.dp),
                        what = "changes",
                        compact = true,
                    )
                } else {
                    val said = when (patch.side) {
                        Side.Staged -> "All of it is staged."
                        Side.Unstaged -> "None of it is staged."
                        Side.All -> null
                    }
                    said?.let { KText(it, tokens.type.micro, tokens.color.mute, Modifier.padding(horizontal = 12.dp).padding(bottom = 8.dp).announce(it)) }
                }
            }
            LayoutChoice(split, layout::choose, Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 8.dp))
            DiffHeader(file.path, file.status, patch.counts, from = file.from)
            SelectionContainer(Modifier.weight(1f)) {
                key(patch) { PatchView(patch.text, langOf(path), split, Modifier.fillMaxSize()) }
            }
        }
    }
}

// Lazy, because a patch git may hand over at 64 MiB is far more rows than one column can lay out
// at once. Lines wrap: rows that come and go cannot hold a sideways scroll position in common.
@Composable
fun PatchView(diff: String, lang: String?, split: Boolean, modifier: Modifier = Modifier) {
    val safe = LocalSafeArea.current
    val patch = remember(diff) { ReadPatch(diff) }
    val look = rememberDiffLook(patch.rows, lang)
    LazyColumn(modifier.fillMaxWidth(), contentPadding = PaddingValues(start = safe.left, end = safe.right, bottom = 16.dp + safe.bottom)) {
        patchRows(patch, look, split)
    }
}
