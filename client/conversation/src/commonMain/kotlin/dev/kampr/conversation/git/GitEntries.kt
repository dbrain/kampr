package dev.kampr.conversation.git

import androidx.compose.runtime.Immutable
import dev.kampr.conversation.files.FilePatch
import dev.kampr.conversation.files.childPath
import dev.kampr.shared.net.RepoChange
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.review.ON_BRANCH
import dev.kampr.shared.review.ReviewKey

enum class Area(val title: String) { Conflicted("Conflicted"), Staged("Staged"), Unstaged("Unstaged"), Untracked("Untracked"), Committed("Committed") }

@Immutable
data class GitEntry(val change: RepoChange, val area: Area, val letter: String, val of: String? = null) {
    val path: String get() = change.path
    val id: String get() = "${area.name}${of.orEmpty()}:$path"

    // A staged rename is two paths in the index, and only one of them moved is half of it.
    val paths: List<String> get() = listOfNotNull(change.path, change.orig?.takeIf { area == Area.Staged })
}

// Porcelain letters: `staged` is the index and `unstaged` the work tree. A file staged and then
// edited again is in both lists, which is what git itself would say.
fun entriesOf(changes: List<RepoChange>): List<GitEntry> {
    val (conflicted, rest) = changes.partition { it.conflict || it.staged == "U" || it.unstaged == "U" }
    val (untracked, tracked) = rest.partition { it.staged == "?" }
    return conflicted.map { GitEntry(it, Area.Conflicted, "U") } +
        tracked.filter { it.staged.isMarked() }.map { GitEntry(it, Area.Staged, it.staged) } +
        tracked.filter { it.unstaged.isMarked() }.map { GitEntry(it, Area.Unstaged, it.unstaged) } +
        untracked.map { GitEntry(it, Area.Untracked, "?") }
}

private fun String.isMarked(): Boolean = isNotBlank() && this != "?" && this != "!"

fun committedEntries(root: String, of: String, files: List<FilePatch>): List<GitEntry> = files.map { GitEntry(RepoChange(it.path, childPath(root, it.path), orig = it.from), Area.Committed, it.status, of) }

fun madeOn(of: String?): String = when (of) {
    null -> "On what is not committed"
    ON_BRANCH -> "On everything on this branch"
    else -> "On commit ${of.take(7)}"
}

fun branchName(repo: RepoSummary): String = repo.branch ?: repo.head ?: "HEAD"

fun reviewKey(node: String, repo: RepoSummary) = ReviewKey(node, repo.root, branchName(repo))

fun counted(n: Int, one: String, many: String = "${one}s"): String = if (n == 1) "1 $one" else "$n $many"
