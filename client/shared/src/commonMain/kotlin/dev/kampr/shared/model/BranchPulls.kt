package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.ServerMsg

@Immutable
data class PullOf(val repo: String, val branch: String)

val RepoSummary.pullOf: PullOf? get() = PullOf(repo ?: return null, branch ?: return null)

// `told` is whether anybody has answered, so none is told from not known yet.
@Immutable
data class PullLook(val pull: BranchPull? = null, val told: Boolean = false, val waiting: Boolean = false, val failed: String? = null)

// docs/37 §8 on this device, by repository and branch: a pane's title bar and Review changes read the
// one answer. `hub` is null where the node this device is connected to does not say.
@Stable
class BranchPulls(private val hub: () -> String?, private val send: (ClientMsg) -> Unit) {
    private var looks: Map<PullOf, PullLook> by mutableStateOf(emptyMap())
    private val asked = HashMap<String, PullOf>()
    private var node: String? = null
    private var turns = 0

    val offered: Boolean get() = hub() != null

    fun of(key: PullOf): PullLook = looks[key] ?: PullLook()

    fun ask(key: PullOf, fresh: Boolean = false) {
        val hub = hub() ?: return
        if (node != hub) looks = emptyMap()
        node = hub
        val rid = "${ManageOp.PullOne.OP}:${++turns}"
        asked.values.removeAll { it == key }
        asked[rid] = key
        looks = looks + (key to of(key).copy(waiting = true))
        send(ClientMsg.Manage(ManageOp.PullOne(hub, key.repo, key.branch, fresh), rid))
    }

    fun acked(ack: ServerMsg.Managed) {
        val key = asked.remove(ack.rid ?: return) ?: return
        val look = if (ack.ok) {
            PullLook(ack.pull, told = true)
        } else {
            of(key).copy(told = true, waiting = false, failed = ack.message?.let(::plainText)?.takeIf { it.isNotEmpty() } ?: "it was refused")
        }
        looks = looks + (key to look)
    }

    // The socket these went out on is gone, and so are their answers. The next one asks again.
    fun dropped() {
        asked.clear()
        looks = looks.mapValues { it.value.copy(waiting = false) }
    }
}
