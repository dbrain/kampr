package dev.kampr.shared.ui

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.BranchPulls
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.newSendId
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.reply
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.review.PullPicking
import dev.kampr.shared.review.Reviews
import dev.kampr.shared.review.Viewed
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.GitOp
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.onSubscription

@Immutable
data class GitAnswer(val ok: Boolean, val code: String? = null, val message: String? = null, val sha: String? = null, val url: String? = null)

// An agent a review can go to. `here` is one working in the repository, and `asking` one whose
// question would take the message as its answer.
@Immutable
data class Reviewer(val pane: String, val name: String, val agent: String, val here: Boolean, val asking: Boolean)

// What the git screen does to a repository and says to the agents in it (docs/33).
interface RepoDesk {
    val reviews: Reviews
    val viewed: Viewed

    // docs/37 §8: the pull requests of branches, and what of each is picked to be sent.
    val pulls: BranchPulls
    val picks: PullPicking

    // The `git.*` ops this device may send that node, by name.
    fun offers(nodeId: String): Set<String>
    suspend fun run(op: GitOp): GitAnswer
    fun reviewers(nodeId: String, root: String): List<Reviewer>

    // Whether the message left this device.
    fun send(pane: String, message: String): Boolean
}

open class NoRepoDesk : RepoDesk {
    override val reviews = Reviews()
    override val viewed = Viewed()
    override val pulls = BranchPulls({ null }) {}
    override val picks = PullPicking()
    override fun offers(nodeId: String): Set<String> = emptySet()
    override suspend fun run(op: GitOp) = GitAnswer(ok = false, message = "This device is not connected to a node.")
    override fun reviewers(nodeId: String, root: String): List<Reviewer> = emptyList()
    override fun send(pane: String, message: String) = false
}

val LocalRepoDesk = staticCompositionLocalOf<RepoDesk> { NoRepoDesk() }

private const val DROPPED = "The connection dropped before the machine answered, so this may or may not have happened."

internal class AppRepoDesk(private val state: AppState) : RepoDesk {
    override val reviews: Reviews get() = state.reviews
    override val viewed: Viewed get() = state.viewed
    override val pulls: BranchPulls get() = state.branchPulls
    override val picks: PullPicking get() = state.pullPicks

    override fun offers(nodeId: String): Set<String> {
        if (!state.store.canManage) return emptySet()
        return state.store.herd.value.nodes.firstOrNull { it.id == nodeId }?.ops.orEmpty().filterTo(HashSet()) { it.startsWith("git.") }
    }

    override suspend fun run(op: GitOp): GitAnswer {
        val rid = "git-${newSendId()}"
        val answered = state.store.acks
            .onSubscription { state.connection.send(ClientMsg.Manage(op, rid)) }
            .filter { it.rid == rid }
            .map(::answerOf)
        val dropped = state.store.status.filter { it !is ConnectionStatus.Live }.map { GitAnswer(ok = false, message = DROPPED) }
        return merge(answered, dropped).first()
    }

    private fun answerOf(ack: ServerMsg.Managed) = GitAnswer(ack.ok, ack.code, ack.message, ack.sha, ack.url)

    override fun reviewers(nodeId: String, root: String): List<Reviewer> {
        if (state.store.readOnly) return emptyList()
        return reviewersOf(state.store.herd.value.panes, nodeId, root) { state.store.pane(it).pending?.question != null }
    }

    // Refused here with no connection rather than left in the pane as one that never went: the review
    // is still in hand, and sending it again would send it twice.
    override fun send(pane: String, message: String): Boolean = state.store.status.value is ConnectionStatus.Live &&
        state.store.pane(pane).reply(message, state.store.paneInfo(pane).paints, wallClockMillis(), send = state.connection::send)
}

// The agent offered first is the one working in the repository, its top directory before one below
// it, and the rest of that machine's before another's.
internal fun reviewersOf(panes: List<PaneInfo>, nodeId: String, root: String, asking: (String) -> Boolean = { false }): List<Reviewer> {
    fun depth(pane: PaneInfo): Int {
        val cwd = pane.cwd
        return when {
            pane.nodeId != nodeId -> 3
            cwd == root -> 0
            cwd != null && cwd.startsWith("$root/") -> 1
            else -> 2
        }
    }
    return panes.filter { it.agent != null && it.exited == null }.sortedBy(::depth).map { pane ->
        Reviewer(pane.id, paneTitle(pane), pane.agent.orEmpty(), depth(pane) < 2, statusOf(pane) == AgentStatus.Blocked || asking(pane.id))
    }
}
