package dev.kampr.conversation.git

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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.DisableSelection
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
import dev.kampr.conversation.diff.ROOMY
import dev.kampr.conversation.diff.diffCounts
import dev.kampr.conversation.files.CommitParts
import dev.kampr.conversation.files.EntryRow
import dev.kampr.conversation.files.FilesBar
import dev.kampr.conversation.files.Load
import dev.kampr.conversation.files.LoadGate
import dev.kampr.conversation.files.baseName
import dev.kampr.conversation.files.gitWord
import dev.kampr.conversation.files.rememberLoad
import dev.kampr.conversation.files.textOf
import dev.kampr.shared.net.branchAttachmentId
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.net.decodeRepo
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.review.ON_BRANCH
import dev.kampr.shared.review.ReviewKey
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.FilesNav
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalDiffLayout
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalRepoDesk
import dev.kampr.shared.ui.LocalSafeArea

// A patch that touches more files than this opens folded, so the list of what it touched is what
// shows first rather than the first file's lines.
private const val OPEN_UP_TO = 6
private val FILES_WIDE = 260.dp

// `of` is what a comment made here says it was made on, `rev` where the files ended up, and `id` the
// patch with and without whitespace.
private class Committed(val repo: String, val of: String, val rev: String, val title: String, val subtitle: String, val id: (ignoreSpace: Boolean) -> String)

@Composable
fun CommitView(place: FilesPlace.Commit, nav: FilesNav, modifier: Modifier = Modifier) = CommittedScreen(
    place,
    remember(place) { Committed(place.repo, place.sha, place.sha, place.sha.take(7), baseName(place.repo)) { commitAttachmentId(place.repo, place.sha, it) } },
    nav,
    modifier,
)

@Composable
fun BranchView(place: FilesPlace.Branch, nav: FilesNav, modifier: Modifier = Modifier) = CommittedScreen(
    place,
    remember(place) { Committed(place.repo, ON_BRANCH, "HEAD", "Everything on this branch", "Since ${place.base}") { branchAttachmentId(place.repo, it) } },
    nav,
    modifier,
)

@Composable
private fun CommittedScreen(place: FilesPlace, what: Committed, nav: FilesNav, modifier: Modifier) {
    val tokens = Kampr.tokens
    var attempt by remember(place) { mutableIntStateOf(0) }
    val load = rememberLoad(place.anchor, what.id(false), attempt) { got -> textOf(got)?.let(::readParts) }
    val bar = @Composable {
        FilesBar(what.title, what.subtitle, nav) {
            // A commit never changes; the branch gains one whenever its agent makes one.
            if (what.of == ON_BRANCH) GlyphTarget(KamprIcons.restart, "Read the branch again", tokens.color.dim, { attempt++ }, target = LANDSCAPE_TOUCH, glyph = 15.dp)
        }
    }
    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        if (load is Load.Ready) {
            Parts(place, what, load.value, attempt, nav, bar)
        } else {
            bar()
            LoadGate(load, "this patch", { attempt++ }) { }
        }
    }
}

@Composable
private fun Parts(place: FilesPlace, what: Committed, parts: CommitParts, attempt: Int, nav: FilesNav, bar: @Composable () -> Unit) {
    val io = LocalPaneIo.current
    val desk = LocalRepoDesk.current
    val scope = rememberCoroutineScope()
    // The review is the branch's, and which branch that is only the summary says.
    val summary = rememberLoad(place.anchor, repoAttachmentId(what.repo), attempt) { got -> decodeRepo(got.bytes) }
    val repo = (summary as? Load.Ready)?.value
    val key = repo?.let { reviewKey(place.nodeId, it) } ?: ReviewKey(place.nodeId, what.repo, what.rev)
    val source = rememberInPlace("git-source") { CommittedPatches(io, place.anchor, what.rev, what.id) }
    val book = rememberInPlace("git-book") { PatchBook(source) }
    remember(parts) { source.hold(parts) }
    val hand = rememberHand()
    val work = remember(place, desk) { RepoWork(place.nodeId, desk, scope) { } }
    val state = remember(key, repo != null, book, work, parts) {
        Reading(key, book, hand, work, desk, reviews = repo != null && !io.readOnly, of = what.of, foldedFirst = parts.files.size > OPEN_UP_TO) {
            nav.open(FilesPlace.File(place.nodeId, place.anchor, it.change.abs))
        }
    }
    val entries = remember(parts) { committedEntries(what.repo, what.of, parts.files) }
    val counts = remember(parts) { parts.files.map { diffCounts(it.text) } }
    val review = desk.reviews.of(key)
    val list = rememberLazyListState()
    var target by rememberSaveable { mutableStateOf<String?>(null) }
    var reached by rememberSaveable { mutableStateOf(false) }
    var finishing by rememberSaveable { mutableStateOf(false) }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= ROOMY
        val split = LocalDiffLayout.current.split(wide)
        val sheets = rememberSheets(state, entries, review.comments, split)
        val several = entries.size > 1
        fun go(entry: GitEntry) {
            state.fold(entry, false)
            target = entry.id
        }
        val head = DiffHead(1 + if (several && !wide) entries.size else 0) {
            item(key = "head") { Head(parts.header, counts) }
            if (several && !wide) {
                items(entries.indices.toList(), key = { "listed-$it" }) { at -> DisableSelection { FileEntry(entries[at], counts[at], Modifier.padding(start = 8.dp, end = 12.dp)) { go(entries[at]) } } }
            }
        }
        GoTo(target, sheets, list, head.size) { target = null }
        GoToLines((place as? FilesPlace.Branch)?.at.takeUnless { reached }, state, sheets, list, head.size, split) { reached = true }

        Column(Modifier.fillMaxSize()) {
            bar()
            Notices(work)
            Row(Modifier.weight(1f)) {
                if (several && wide) {
                    val safe = LocalSafeArea.current
                    LazyColumn(
                        Modifier.width(FILES_WIDE + safe.left).fillMaxHeight(),
                        contentPadding = PaddingValues(start = 8.dp + safe.left, top = 10.dp, bottom = 16.dp + safe.bottom),
                    ) {
                        items(entries.indices.toList(), key = { it }) { at -> FileEntry(entries[at], counts[at]) { go(entries[at]) } }
                    }
                }
                Diffs(state, sheets, list, split, wide, parts, ({ finishing = true }).takeUnless { review.isEmpty }, Modifier.weight(1f), head)
            }
        }
        if (finishing) ReviewAsk(place.nodeId, state, entries, if (wide) Breakpoint.Desktop else Breakpoint.Portrait) { finishing = false }
    }
}

@Composable
private fun Head(header: String, counts: List<DiffCounts>) {
    val tokens = Kampr.tokens
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (header.isNotBlank()) {
            KText(
                header,
                tokens.code(tokens.type.caption),
                tokens.color.dim,
                Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                maxLines = Int.MAX_VALUE,
            )
        }
        if (counts.isEmpty()) return@Column
        DisableSelection {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                KText("${counted(counts.size, "file")} changed", tokens.type.meta, tokens.color.dim)
                CountWords(DiffCounts(counts.sumOf { it.added }, counts.sumOf { it.removed }))
            }
        }
    }
}

@Composable
private fun FileEntry(entry: GitEntry, counts: DiffCounts, modifier: Modifier = Modifier, onClick: () -> Unit) {
    EntryRow(
        null,
        entry.path,
        entry.change.orig?.let { "from $it" },
        entry.letter,
        "Go to ${entry.path}, ${gitWord(entry.letter)}, ${counts.added} added, ${counts.removed} removed",
        trailing = { Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) { CountWords(counts) } },
        modifier = modifier,
        onClick = onClick,
    )
}
