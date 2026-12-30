package dev.kampr.conversation.git

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.EntryRow
import dev.kampr.conversation.files.FilesIcons
import dev.kampr.conversation.files.SectionLabel
import dev.kampr.conversation.files.gitWord
import dev.kampr.shared.model.PullLook
import dev.kampr.shared.net.RepoCommit
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.review.ON_BRANCH
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.util.relativeSeconds
import dev.kampr.shared.wire.GitOp

@Composable
internal fun ChangesList(
    repo: RepoSummary,
    entries: List<GitEntry>,
    work: RepoWork,
    comments: Map<String, Int>,
    onEntry: (GitEntry) -> Unit,
    onCommit: (RepoCommit) -> Unit,
    onBranch: (base: String) -> Unit,
    modifier: Modifier = Modifier,
    look: PullLook? = null,
    onPull: () -> Unit = {},
) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val now = remember(repo) { wallClockMillis() }
    LazyColumn(modifier, contentPadding = PaddingValues(start = 12.dp + safe.left, end = 8.dp, bottom = 12.dp)) {
        // There before there is anything to say: put in later, it would be scrolled past.
        if (look != null) item(key = "pull") { PullEntry(look, onPull) }
        if (entries.isEmpty()) {
            item(key = "clean") {
                KText("Nothing has changed since ${repo.head ?: "HEAD"}.", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(vertical = 12.dp))
            }
        }
        for (area in Area.entries) {
            val here = entries.filter { it.area == area }
            if (here.isEmpty()) continue
            item(key = area.name) { AreaHead(area, here, work) }
            items(here, key = { it.id }) { entry -> ChangeRow(entry, work, comments[entry.id] ?: 0) { onEntry(entry) } }
        }
        if (repo.log.isNotEmpty()) item(key = "log") { SectionLabel("Recent commits") }
        repo.base?.let { base ->
            item(key = "branch") {
                EntryRow(
                    KamprIcons.branch,
                    "Everything on this branch",
                    withComments("Every commit since $base", comments[ON_BRANCH] ?: 0),
                    null,
                    "Everything on this branch, every commit since $base",
                ) { onBranch(base) }
            }
        }
        items(repo.log, key = { "log-${it.sha}" }) { commit ->
            val ago = relativeSeconds(commit.`when`, now)
            EntryRow(
                FilesIcons.commit,
                commit.subject.ifEmpty { commit.short },
                withComments("${commit.short} · ${commit.author} · $ago", comments[commit.sha] ?: 0),
                null,
                "Commit ${commit.short}, ${commit.subject}, by ${commit.author}, $ago ago",
            ) { onCommit(commit) }
        }
    }
}

private fun withComments(facts: String, comments: Int) = if (comments == 0) facts else "$facts · ${counted(comments, "comment")}"

@Composable
private fun AreaHead(area: Area, here: List<GitEntry>, work: RepoWork) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        SectionLabel("${area.title} · ${here.size}", Modifier.weight(1f))
        if (work.busy != null) return@Row
        val accent = Kampr.tokens.color.accent
        when (area) {
            Area.Staged -> if (work.can(GitOp.UNSTAGE)) HunkVerb("Unstage all", "Unstage all ${here.size}", accent) { work.unstage(here) }
            Area.Unstaged, Area.Untracked -> if (work.can(GitOp.STAGE)) HunkVerb("Stage all", "Stage all ${area.title.lowercase()}, ${here.size}", accent) { work.stage(here) }
            Area.Conflicted, Area.Committed -> Unit
        }
    }
}

@Composable
private fun ChangeRow(entry: GitEntry, work: RepoWork, comments: Int, onOpen: () -> Unit) {
    val word = gitWord(entry.letter)
    val path = entry.path
    val dir = path.substringBeforeLast('/', "")
    val facts = listOfNotNull(
        entry.change.orig?.let { "from $it" } ?: dir.ifEmpty { null },
        counted(comments, "comment").takeIf { comments > 0 },
    ).joinToString(" · ")
    EntryRow(
        null,
        path.substringAfterLast('/'),
        facts,
        entry.letter,
        "Changes to $path, ${entry.area.title.lowercase()}, $word",
        trailing = {
            DiscardGlyph(work, entry)
            StageGlyph(work, entry)
        },
        onClick = onOpen,
    )
}
