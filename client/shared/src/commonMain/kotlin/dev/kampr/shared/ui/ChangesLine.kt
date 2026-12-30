package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.brief
import dev.kampr.shared.model.name
import dev.kampr.shared.model.pullOf
import dev.kampr.shared.model.standing
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.net.decodeRepo
import dev.kampr.shared.net.nowMillis
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.grouped
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.PaneInfo
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

internal const val CHANGES_EVERY_MS = 10_000L

// A machine that takes long to answer is asked less often, so it is never at this most of the time.
private const val REST_PER_ASK = 10

private val TRUNKS = setOf("main", "master")

// What the branch a pane is on has to show: what is not committed, and how its pull request stands.
@Composable
internal fun repoExtras(info: PaneInfo?, height: Dp): List<LineExtra> {
    val repo = rememberChanges(info)
    if (info == null || repo == null) return emptyList()
    return listOfNotNull(changesExtra(info, repo, height), pullExtra(info, repo, height))
}

// Null with none, and from a node that does not count them.
@Composable
private fun changesExtra(info: PaneInfo, repo: RepoSummary, height: Dp): LineExtra? {
    val (added, removed) = (repo.added ?: return null) to (repo.removed ?: return null)
    if (repo.changes.isEmpty()) return null
    val open = LocalOpenPlace.current
    val files = if (repo.changes.size == 1) "1 file" else "${grouped(repo.changes.size.toLong())} files"
    val said = "Review changes: $files, ${grouped(added)} added, ${grouped(removed)} removed"
    return LineExtra(
        said,
        draw = { ChangesButton(said, files, added, removed, height) { open(FilesPlace.Repo(info.nodeId, info.id, repo.root)) } },
        spare = true,
    )
}

@Composable
private fun pullExtra(info: PaneInfo, repo: RepoSummary, height: Dp): LineExtra? {
    val key = repo.pullOf?.takeIf { it.branch !in TRUNKS }
    val pull = rememberBranchPull(key, LocalLooking.current.shown && !LocalCovered.current)?.pull
    if (key == null || pull == null) return null
    val open = LocalOpenPlace.current
    val said = (listOf("Pull request ${pull.name}") + pull.standing().map { it.text }).joinToString(", ")
    return LineExtra(
        said,
        draw = { PullButton(said, pull, height) { open(FilesPlace.Pull(info.nodeId, info.id, repo.root, key, repo.base)) } },
        spare = true,
    )
}

@Composable
private fun PullButton(said: String, pull: BranchPull, height: Dp, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    LineSays(said, height, onClick) {
        KText(pull.name, tokens.type.meta, tokens.color.dim)
        for (fact in pull.brief()) KText(fact.text, tokens.type.meta, if (fact.bad) tokens.color.blocked else tokens.color.dim)
    }
}

@Composable
private fun ChangesButton(said: String, files: String, added: Long, removed: Long, height: Dp, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    LineSays(said, height, onClick) {
        IconGlyph(KamprIcons.branch, 14.dp, tokens.color.dim)
        if (added > 0) KText("+${grouped(added)}", tokens.type.meta, tokens.color.done)
        if (removed > 0) KText("−${grouped(removed)}", tokens.type.meta, tokens.color.blocked)
        if (added == 0L && removed == 0L) KText(files, tokens.type.meta, tokens.color.dim)
    }
}

@Composable
private fun LineSays(said: String, height: Dp, onClick: () -> Unit, content: @Composable RowScope.() -> Unit) {
    Box(Modifier.height(height).action(said, onClick, RoundedCornerShape(Kampr.tokens.radii.sm)), contentAlignment = Alignment.Center) {
        Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp), content = content)
        Hint(said)
    }
}

// Asked on arrival, whenever the agent's status moves or somebody comes back to the pane, and every
// so often while the agent works.
@Composable
private fun rememberChanges(info: PaneInfo?): RepoSummary? {
    val io = LocalPaneIo.current
    val looking = LocalLooking.current
    val covered = LocalCovered.current
    val status = info?.let(::statusOf)
    val pane = info?.id
    val cwd = info?.cwd
    var held by remember(pane, cwd) { mutableStateOf<RepoSummary?>(null) }
    var turn by remember { mutableIntStateOf(0) }
    LaunchedEffect(status, looking.at, covered) { turn++ }
    val seen by rememberUpdatedState(looking.shown && !covered && !io.readOnly)
    val working by rememberUpdatedState(status == AgentStatus.Working)
    LaunchedEffect(io, pane, cwd) {
        if (pane == null || cwd == null) return@LaunchedEffect
        while (true) {
            snapshotFlow { seen }.first { it }
            // A hidden tab gets no frames, so no recomposition tells it that it is hidden.
            withFrameNanos { }
            val asked = turn
            val began = nowMillis()
            when (val got = io.attachment(pane, repoAttachmentId(cwd))) {
                is AttachmentBytes.Ok -> held = decodeRepo(got.bytes)
                is AttachmentBytes.Failed -> if (got.missing) held = null
            }
            val rest = maxOf(CHANGES_EVERY_MS, ((nowMillis() - began) * REST_PER_ASK).toLong())
            val tick = launch {
                if (!working || held?.added == null) return@launch
                delay(rest)
                turn++
            }
            snapshotFlow { turn }.first { it != asked }
            tick.cancel()
        }
    }
    return held
}
