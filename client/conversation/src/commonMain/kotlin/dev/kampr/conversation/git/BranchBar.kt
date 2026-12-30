package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.RepoPr
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.CommandButton
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.Pill
import dev.kampr.shared.ui.Spinner
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.edgeBottom
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.GitOp

private val TRUNKS = setOf("main", "master")

fun drift(repo: RepoSummary): String? {
    val up = repo.upstream ?: return if (repo.remote && repo.branch != null) "Not on the remote yet" else null
    return when {
        repo.ahead > 0 && repo.behind > 0 -> "${repo.ahead} ahead of $up and ${repo.behind} behind"
        repo.ahead > 0 -> "${repo.ahead} ahead of $up"
        repo.behind > 0 -> "${repo.behind} behind $up"
        else -> "Even with $up"
    }
}

private fun doingWords(doing: String) = when (doing) {
    "merge" -> "Merging"
    "rebase" -> "Rebasing"
    "cherry-pick" -> "Cherry-picking"
    "revert" -> "Reverting"
    else -> doing
}

@Composable
internal fun BranchBar(repo: RepoSummary, pull: BranchPull?, work: RepoWork, onBranches: () -> Unit, onPr: () -> Unit) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val browser = LocalUriHandler.current
    val branch = repo.branch ?: "Detached at ${repo.head ?: "?"}"
    Row(
        Modifier.fillMaxWidth().background(tokens.color.surface).edgeBottom().horizontalScroll(rememberScrollState())
            .absolutePadding(left = 12.dp + safe.left, right = 12.dp + safe.right, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (work.can(GitOp.SWITCH)) CommandButton(branch, onBranches, icon = KamprIcons.branch, label = "On $branch, switch branch") else KText(branch, tokens.type.buttonSmall, tokens.color.text)
        repo.doing?.let { Pill(background = tokens.color.blockedBg) { KText(doingWords(it), tokens.type.captionSmall, tokens.color.blocked) } }
        val busy = work.busy
        if (busy != null) {
            Spinner(busy, 16.dp)
            KText("$busy…", tokens.type.captionSmall, tokens.color.dim)
            return@Row
        }
        if (repo.remote) {
            if (repo.behind > 0 && work.can(GitOp.PULL)) CommandButton("Pull ${repo.behind}", work::pull, label = "Pull ${counted(repo.behind, "commit")}")
            if (repo.branch != null && work.can(GitOp.PUSH)) {
                if (repo.upstream == null) {
                    CommandButton("Publish", work::push, primary = true, label = "Push $branch and follow it on the remote")
                } else if (repo.ahead > 0) {
                    CommandButton("Push ${repo.ahead}", work::push, primary = true, label = "Push ${counted(repo.ahead, "commit")}")
                }
            }
            if (work.can(GitOp.FETCH)) CommandButton("Fetch", work::fetch)
        }
        val known = pull?.let { RepoPr(it.number.toInt(), it.url, it.state) } ?: repo.pr
        known?.let { pr ->
            val state = if (pr.draft) "draft" else pr.state.lowercase()
            val url = httpsUrl(pr.url) ?: return@let
            CommandButton("#${pr.number} $state".trim(), { browser.openUri(url) }, icon = KamprIcons.open, label = "Open pull request ${pr.number} in the browser, $state")
        }
        if (known == null && repo.branch != null && repo.branch !in TRUNKS && work.can(GitOp.PR)) CommandButton("Open PR", onPr, label = "Open a pull request for $branch")
        drift(repo)?.let { KText(it, tokens.type.captionSmall, tokens.color.mute, Modifier.announce(it)) }
    }
}
