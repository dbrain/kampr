package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.ROOMY
import dev.kampr.conversation.files.FilesBar
import dev.kampr.conversation.files.Load
import dev.kampr.conversation.files.LoadGate
import dev.kampr.conversation.files.baseName
import dev.kampr.conversation.files.rememberLoad
import dev.kampr.shared.model.pullOf
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.net.decodeRepo
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.FilesNav
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalDiffLayout
import dev.kampr.shared.ui.LocalLooking
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalRepoDesk
import dev.kampr.shared.ui.rememberBranchPull

private val LIST = 340.dp

private enum class Asking { Branches, PullRequest, Review }

// A repository and what is not committed in it: the files on one side and their diffs on the other
// where there is room for both, and the diffs a place of their own (`FilesPlace.Changes`) where there
// is not.
@Composable
fun GitScreen(place: FilesPlace, path: String, at: String?, nav: FilesNav, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val desk = LocalRepoDesk.current
    val scope = rememberCoroutineScope()
    var attempt by remember(place) { mutableIntStateOf(0) }
    val load = rememberLoad(place.anchor, repoAttachmentId(path), attempt) { got -> decodeRepo(got.bytes) }
    val work = remember(place, desk) { RepoWork(place.nodeId, desk, scope) { attempt++ } }
    // A read that fails once there is something to show, a dropped connection most often, says so over
    // what is there rather than taking a half-written message or comment away.
    var held by remember(place) { mutableStateOf<RepoSummary?>(null) }
    LaunchedEffect(load) {
        when (load) {
            is Load.Ready -> held = load.value
            is Load.Failed -> if (held != null) work.note = load.reason
            Load.Loading -> Unit
        }
    }
    val repo = (load as? Load.Ready)?.value ?: held
    val root = repo?.root ?: path
    val bar = @Composable {
        FilesBar(if (at == null) baseName(root) else "Changes", root, nav) {
            GlyphTarget(KamprIcons.restart, "Read the repository again", tokens.color.dim, {
                attempt++
                repo?.pullOf?.let { desk.pulls.ask(it, fresh = true) }
            }, target = LANDSCAPE_TOUCH, glyph = 15.dp)
        }
    }
    Box(modifier.fillMaxSize().background(tokens.color.bg)) {
        if (repo != null) {
            work.root = repo.root
            Repository(place, repo, at, work, attempt, nav, bar)
        } else {
            Column {
                bar()
                LoadGate(load, "this repository", { attempt++ }) { }
            }
        }
    }
}

@Composable
private fun Repository(place: FilesPlace, repo: RepoSummary, at: String?, work: RepoWork, attempt: Int, nav: FilesNav, bar: @Composable () -> Unit) {
    val io = LocalPaneIo.current
    val desk = LocalRepoDesk.current
    val entries = remember(repo) { entriesOf(repo.changes) }
    val key = reviewKey(place.nodeId, repo)
    val book = rememberInPlace("git-book") { PatchBook(WorktreePatches(io, place.anchor)) }
    val hand = rememberHand()
    val state = remember(key, book, work) {
        Reading(key, book, hand, work, desk, reviews = !io.readOnly) { nav.open(FilesPlace.File(place.nodeId, place.anchor, it.change.abs)) }
    }
    val review = desk.reviews.of(key)
    val look = rememberBranchPull(repo.pullOf, LocalLooking.current.shown)
    LaunchedEffect(work.opened) { if (work.opened != null) repo.pullOf?.let { desk.pulls.ask(it, fresh = true) } }
    val message = rememberTextFieldState()
    val list = rememberLazyListState()
    var target by rememberSaveable { mutableStateOf(at) }
    var asking by rememberSaveable { mutableStateOf<Asking?>(null) }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= ROOMY
        val breakpoint = if (wide) Breakpoint.Desktop else Breakpoint.Portrait
        val split = LocalDiffLayout.current.split(maxWidth - LIST >= ROOMY)
        val sheets = if (wide || at != null) rememberSheets(state, entries, review.comments, split) else emptyList()
        GoTo(target, sheets, list, 0) { target = null }
        val send = if (review.isEmpty) null else ({ asking = Asking.Review })

        val files: @Composable (Modifier) -> Unit = { space ->
            ChangesList(
                repo,
                entries,
                work,
                commentsBy(entries, review.comments),
                onEntry = { entry ->
                    if (wide) {
                        state.fold(entry, false)
                        target = entry.id
                    } else {
                        nav.open(FilesPlace.Changes(place.nodeId, place.anchor, repo.root, entry.id))
                    }
                },
                onCommit = { nav.open(FilesPlace.Commit(place.nodeId, place.anchor, repo.root, it.sha)) },
                onBranch = { nav.open(FilesPlace.Branch(place.nodeId, place.anchor, repo.root, it)) },
                space,
                look,
                onPull = { repo.pullOf?.let { nav.open(FilesPlace.Pull(place.nodeId, place.anchor, repo.root, it, repo.base)) } },
            )
        }

        Column(Modifier.fillMaxSize()) {
            bar()
            if (wide || at == null) BranchBar(repo, look?.pull, work, { asking = Asking.Branches }, { asking = Asking.PullRequest })
            Notices(work)
            when {
                wide -> Row(Modifier.weight(1f)) {
                    Column(Modifier.width(LIST).fillMaxHeight()) {
                        files(Modifier.weight(1f).fillMaxWidth())
                        CommitBox(place.anchor, repo, work, message, atFoot = false)
                    }
                    Box(Modifier.width(1.dp).fillMaxHeight().background(Kampr.tokens.color.line))
                    Diffs(state, sheets, list, split, wide, attempt, send, Modifier.weight(1f))
                }

                at != null -> Diffs(state, sheets, list, split, wide, attempt, send, Modifier.weight(1f))

                else -> {
                    files(Modifier.weight(1f).fillMaxWidth())
                    CommitBox(place.anchor, repo, work, message, atFoot = true)
                    if (send != null) ReviewBar(review, send)
                }
            }
        }

        val done = { asking = null }
        when (asking) {
            null -> Unit

            Asking.Branches -> BranchSheet(repo, breakpoint, { branch, create ->
                done()
                work.switch(branch, create)
            }, done)

            Asking.PullRequest -> PullRequestSheet(repo, breakpoint, { title, body, draft, base ->
                done()
                work.openPr(title, body, draft, base)
            }, done)

            Asking.Review -> ReviewAsk(place.nodeId, state, entries, breakpoint, done)
        }
        work.discarding?.let { DiscardSheet(it, breakpoint, work::confirmDiscard) { work.discarding = null } }
    }
}

// By the row each belongs on: the later of a file's two, where it was staged and then edited again,
// and a commit's own.
private fun commentsBy(entries: List<GitEntry>, comments: List<ReviewComment>): Map<String, Int> {
    val (here, committed) = comments.partition { it.of == null }
    val counts = here.groupingBy { it.path }.eachCount()
    return entries.associate { it.path to it.id }.entries.mapNotNull { (path, id) -> counts[path]?.let { id to it } }.toMap() +
        committed.groupBy { it.of.orEmpty() }.mapValues { it.value.size }
}
