package dev.kampr.conversation.git

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.partialPatch
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.ui.GitAnswer
import dev.kampr.shared.ui.RepoDesk
import dev.kampr.shared.wire.ApplyTo
import dev.kampr.shared.wire.GitOp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

class Discarding(val what: String, val warning: String, val op: GitOp)

// What is being done to one repository: one write at a time, since each moves what the next one
// would be about, and the repository read again after every one whatever came of it.
@Stable
class RepoWork(private val node: String, private val desk: RepoDesk, private val scope: CoroutineScope, private val reload: () -> Unit) {
    var root by mutableStateOf("")
    var busy by mutableStateOf<String?>(null)
        private set
    var refusal by mutableStateOf<Refusal?>(null)
    var note by mutableStateOf<String?>(null)
    var opened by mutableStateOf<String?>(null)
        private set
    var discarding by mutableStateOf<Discarding?>(null)

    fun can(op: String): Boolean = op in desk.offers(node)

    fun run(doing: String, op: GitOp, done: (GitAnswer) -> Unit = {}) {
        if (busy != null) return
        busy = doing
        refusal = null
        note = null
        scope.launch {
            val answer = desk.run(op)
            busy = null
            if (answer.ok) done(answer) else refusal = refusalOf(doing, answer)
            reload()
        }
    }

    fun stage(entries: List<GitEntry>) = run("Staging", GitOp.Stage(node, root, entries.flatMap { it.paths }.distinct()))

    fun unstage(entries: List<GitEntry>) = run("Unstaging", GitOp.Unstage(node, root, entries.flatMap { it.paths }.distinct()))

    fun discard(entry: GitEntry) {
        val warning = when (entry.area) {
            Area.Untracked -> "Git has never had this file, so it is deleted and cannot be brought back."
            else -> "The file goes back to what is staged, or to the last commit where nothing is. What it holds now cannot be brought back."
        }
        discarding = Discarding(if (entry.area == Area.Untracked) "Delete ${entry.path}?" else "Discard the changes to ${entry.path}?", warning, GitOp.Discard(node, root, listOf(entry.path)))
    }

    // Staged lines are unstaged and unstaged ones staged. Either way a patch goes to the index.
    fun move(entry: GitEntry, patch: String, lines: List<PatchRow.Line>) {
        val back = entry.area == Area.Staged
        val some = part(patch, if (back) ReviewSide.New else ReviewSide.Old, lines) ?: return
        run(if (back) "Unstaging" else "Staging", GitOp.Apply(node, root, some, ApplyTo.Index, reverse = back))
    }

    fun discard(entry: GitEntry, patch: String, lines: List<PatchRow.Line>, what: String) {
        val some = part(patch, ReviewSide.New, lines) ?: return
        discarding = Discarding("Discard $what in ${entry.path}?", "The file loses this change, and it cannot be brought back.", GitOp.Apply(node, root, some, ApplyTo.Worktree, reverse = true))
    }

    private fun part(patch: String, held: ReviewSide, lines: List<PatchRow.Line>): String? {
        val refs = lines.filter { it.changed }.mapNotNullTo(HashSet()) { it.ref }
        val some = partialPatch(patch, held) { side, number -> LineRef(side, number) in refs }
        if (some == null) refusal = Refusal("Staging", null, "Git's patch for this file has a shape Kampr cannot take apart. Do the whole file instead.")
        return some
    }

    fun confirmDiscard() {
        val asked = discarding ?: return
        discarding = null
        run("Discarding", asked.op)
    }

    fun commit(message: String, amend: Boolean, done: () -> Unit) = run("Committing", GitOp.Commit(node, root, message, amend)) {
        note = if (amend) "Amended as ${short(it.sha)}" else "Committed as ${short(it.sha)}"
        done()
    }

    fun switch(branch: String, create: Boolean) = run("Switching", GitOp.Switch(node, root, branch, create)) { opened = null }

    fun fetch() = run("Fetching", GitOp.Fetch(node, root))

    fun pull() = run("Pulling", GitOp.Pull(node, root)) { note = "Pulled" }

    fun push() = run("Pushing", GitOp.Push(node, root)) { note = "Pushed" }

    fun openPr(title: String, body: String, draft: Boolean, base: String?) = run("Opening the pull request", GitOp.OpenPr(node, root, title, body, draft, base)) { opened = it.url }

    private fun short(sha: String?) = sha?.take(7) ?: "a new commit"
}
