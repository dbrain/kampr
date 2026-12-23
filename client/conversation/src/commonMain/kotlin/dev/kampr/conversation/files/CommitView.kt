package dev.kampr.conversation.files

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.CountWords
import dev.kampr.conversation.diff.DiffCounts
import dev.kampr.conversation.diff.DiffHeader
import dev.kampr.conversation.diff.DiffLook
import dev.kampr.conversation.diff.LayoutChoice
import dev.kampr.conversation.diff.ROOMY
import dev.kampr.conversation.diff.ReadPatch
import dev.kampr.conversation.diff.patchRows
import dev.kampr.conversation.diff.rememberDiffLook
import dev.kampr.conversation.syntax.langOf
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.FilesNav
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalDiffLayout
import dev.kampr.shared.ui.LocalSafeArea
import kotlinx.coroutines.launch

// A commit that touches more files than this opens folded, so the list of what it touched is
// what shows first rather than the first file's patch.
private const val OPEN_UP_TO = 6
private val FILES_WIDE = 260.dp

private class CommitFile(val patch: FilePatch) {
    val read = ReadPatch(patch.text)
}

private class ReadCommit(val header: String, val files: List<CommitFile>) {
    val counts = DiffCounts(files.sumOf { it.read.counts.added }, files.sumOf { it.read.counts.removed })
}

@Composable
fun CommitView(place: FilesPlace.Commit, nav: FilesNav, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    var attempt by remember(place) { mutableIntStateOf(0) }
    val load = rememberLoad(place.anchor, commitAttachmentId(place.repo, place.sha), attempt) { got ->
        textOf(got)?.let(::splitCommit)?.let { parts -> ReadCommit(parts.header, parts.files.map(::CommitFile)) }
    }

    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        FilesBar(place.sha.take(7), baseName(place.repo), nav)
        LoadGate(load, "this commit", { attempt++ }) { commit -> Parts(place, commit, nav) }
    }
}

@Composable
private fun Parts(place: FilesPlace.Commit, commit: ReadCommit, nav: FilesNav) {
    val safe = LocalSafeArea.current
    val layout = LocalDiffLayout.current
    val scope = rememberCoroutineScope()
    val list = rememberLazyListState()
    var folded by rememberSaveable { mutableStateOf(if (commit.files.size > OPEN_UP_TO) commit.files.indices.toList() else emptyList()) }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val roomy = maxWidth >= ROOMY
        val split = layout.split(roomy)
        val several = commit.files.size > 1
        val ahead = 1 + if (several && !roomy) commit.files.size else 0

        // Where file `at` starts, in the list as it is folded now.
        fun jump(at: Int) {
            folded = folded - at
            val before = (0 until at).sumOf { 1 + if (it in folded) 0 else commit.files[it].read.size(split) }
            scope.launch { list.scrollToItem(ahead + before) }
        }
        Row(Modifier.fillMaxSize()) {
            if (several && roomy) {
                LazyColumn(
                    Modifier.width(FILES_WIDE + safe.left).fillMaxHeight(),
                    contentPadding = PaddingValues(start = 8.dp + safe.left, top = 10.dp, bottom = 16.dp + safe.bottom),
                ) {
                    items(commit.files.size, key = { it }) { at -> FileEntry(commit.files[at]) { jump(at) } }
                }
            }
            Patches(place, commit, nav, list, split, several && !roomy, folded, { folded = it }, ::jump, Modifier.weight(1f))
        }
    }
}

@Composable
private fun Patches(
    place: FilesPlace.Commit,
    commit: ReadCommit,
    nav: FilesNav,
    list: LazyListState,
    split: Boolean,
    listed: Boolean,
    folded: List<Int>,
    onFolded: (List<Int>) -> Unit,
    onJump: (Int) -> Unit,
    modifier: Modifier,
) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val layout = LocalDiffLayout.current
    val look = rememberDiffLook(emptyList(), null)
    val looks: List<DiffLook> = remember(commit, look) { commit.files.map { look.copy(lang = langOf(it.patch.path), digits = it.read.digits) } }
    SelectionContainer(modifier) {
        LazyColumn(
            Modifier.fillMaxSize(),
            state = list,
            contentPadding = PaddingValues(start = 12.dp + safe.left, end = 12.dp + safe.right, top = 10.dp, bottom = 16.dp + safe.bottom),
        ) {
            item(key = "header") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    KText(
                        commit.header,
                        tokens.code(tokens.type.caption),
                        tokens.color.dim,
                        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                        maxLines = Int.MAX_VALUE,
                    )
                    if (commit.files.isNotEmpty()) {
                        LayoutChoice(split, layout::choose, Modifier.fillMaxWidth())
                        DisableSelection {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                                KText(if (commit.files.size == 1) "1 file changed" else "${commit.files.size} files changed", tokens.type.meta, tokens.color.dim)
                                CountWords(commit.counts)
                            }
                        }
                    }
                }
            }
            if (listed) {
                items(commit.files.size, key = { "listed-$it" }) { at -> DisableSelection { FileEntry(commit.files[at]) { onJump(at) } } }
            }
            commit.files.forEachIndexed { at, file ->
                val open = at !in folded
                stickyHeader(key = "file-$at", contentType = "file") {
                    DiffHeader(
                        file.patch.path,
                        file.patch.status,
                        file.read.counts,
                        Modifier.background(tokens.color.bg).padding(top = 8.dp),
                        open = open,
                        onFold = { onFolded(if (open) folded + at else folded - at) },
                        from = file.patch.from,
                        onOpen = { nav.open(FilesPlace.File(place.nodeId, place.anchor, childPath(place.repo, file.patch.path))) },
                    )
                }
                if (open) patchRows(file.read, looks[at], split, "file-$at")
            }
        }
    }
}

@Composable
private fun FileEntry(file: CommitFile, onClick: () -> Unit) {
    EntryRow(
        null,
        file.patch.path,
        file.patch.from?.let { "from $it" },
        file.patch.status,
        "Go to ${file.patch.path}, ${gitWord(file.patch.status)}, ${file.read.counts.added} added, ${file.read.counts.removed} removed",
        trailing = { CountWords(file.read.counts) },
        onClick = onClick,
    )
}
