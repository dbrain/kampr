package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.util.parseIsoMillis
import dev.kampr.shared.wire.AwayAgent
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ServerMsg

private const val KEY_SEEN = "away.seen"
private const val KEY_SINCE = "away.since"
private const val KEY_OFFER = "away.offer"

private const val DIGEST = "away.digest:"
private const val SUMMARY = "away.summary:"

// Nobody touching the app for this long is somebody who was away.
private const val ABSENCE = 30 * 60L

// How often the last touch is written down.
private const val NOTED = 60L

// How far back a device with nothing remembered looks.
private const val FIRST = 8 * 3600L

private val ORDER = listOf("asking", "stuck", "stopped", "finished")

// docs/34 on this device: when it was last looked at, the offer on coming back, and what every
// machine said its agents did in between. An ack names no node, so each ask carries its own.
@Stable
class AwayBook(
    private val prefs: Prefs,
    private val herd: () -> Herd,
    private val send: (ClientMsg) -> Unit,
) {
    var offers: Boolean by mutableStateOf(prefs.get(KEY_OFFER) != "0")
        private set

    // Since when, while there is a return to say something about.
    var back: Long? by mutableStateOf(null)
        private set

    // Hours back from now, in place of since they left.
    var hours: Int? by mutableStateOf(null)
        private set

    var since: Long by mutableStateOf(0L)
        private set

    private var told: Map<String, List<AwayAgent>> by mutableStateOf(emptyMap())

    var waiting: Set<String> by mutableStateOf(emptySet())
        private set

    // Why a machine did not say, by its id.
    var failed: Map<String, String> by mutableStateOf(emptyMap())
        private set

    var summarising: Set<String> by mutableStateOf(emptySet())
        private set

    var refused: Map<String, String> by mutableStateOf(emptyMap())
        private set

    private var round = 0

    // What wants somebody first, then the newest.
    val agents: List<AwayAgent>
        get() = told.values.flatten().sortedWith(
            compareBy<AwayAgent> { ORDER.indexOf(it.state).let { at -> if (at < 0) ORDER.size else at } }.thenByDescending { it.ended },
        )

    // Somebody is here, at `now` in milliseconds.
    fun look(now: Double) {
        val at = (now / 1000).toLong()
        val last = prefs.get(KEY_SEEN)?.toLongOrNull()
        if (last != null && at - last >= ABSENCE) {
            prefs.set(KEY_SINCE, last.toString())
            if (offers) back = last
        }
        if (last == null || at - last >= NOTED || at < last) prefs.set(KEY_SEEN, at.toString())
    }

    // How many agents have moved since they left, off the herd this device already holds.
    fun news(): Int {
        val since = back ?: return 0
        return herd().panes.count { it.agent != null && (parseIsoMillis(it.updatedAt) ?: 0.0) > since * 1000.0 }
    }

    fun dismiss() {
        back = null
    }

    fun offer(on: Boolean) {
        offers = on
        prefs.set(KEY_OFFER, if (on) null else "0")
        if (!on) back = null
    }

    fun open(now: Double, hours: Int? = this.hours) {
        back = null
        this.hours = hours
        val at = (now / 1000).toLong()
        since = hours?.let { at - it * 3600L } ?: prefs.get(KEY_SINCE)?.toLongOrNull() ?: (at - FIRST)
        round++
        told = emptyMap()
        refused = emptyMap()
        val (able, unable) = withAgents().partition { ManageOp.AwayDigest.OP in it.ops }
        failed = unable.associate { it.id to "runs a Kampr too old to say" }
        waiting = able.mapTo(HashSet()) { it.id }
        for (node in able) send(ClientMsg.Manage(ManageOp.AwayDigest(node.id, since), "$DIGEST$round:${node.id}"))
    }

    private fun withAgents(): List<NodeInfo> {
        val herd = herd()
        val with = herd.panes.filter { it.agent != null }.mapTo(HashSet()) { it.nodeId }
        return herd.orderedNodes().filter { it.isReachable && it.id in with }
    }

    fun canSummarise(agent: AwayAgent): Boolean {
        val node = agent.pane.substringBefore('/')
        return herd().nodes.any { it.id == node && ManageOp.AwaySummary.OP in it.ops }
    }

    fun summarise(agent: AwayAgent) {
        if (agent.pane in summarising || !canSummarise(agent)) return
        summarising = summarising + agent.pane
        refused = refused - agent.pane
        send(ClientMsg.Manage(ManageOp.AwaySummary(agent.pane, since), "$SUMMARY$round:${agent.pane}"))
    }

    fun acked(ack: ServerMsg.Managed) {
        val rid = ack.rid ?: return
        if (rid.startsWith(DIGEST)) digested(rid.removePrefix(DIGEST), ack)
        if (rid.startsWith(SUMMARY)) summarised(rid.removePrefix(SUMMARY), ack)
    }

    private fun digested(asked: String, ack: ServerMsg.Managed) {
        if (asked.substringBefore(':') != round.toString()) return
        val node = asked.substringAfter(':')
        waiting = waiting - node
        if (ack.ok) told = told + (node to ack.agents.orEmpty()) else failed = failed + (node to (ack.message ?: "did not say"))
    }

    private fun summarised(asked: String, ack: ServerMsg.Managed) {
        val pane = asked.substringAfter(':')
        summarising = summarising - pane
        if (asked.substringBefore(':') != round.toString()) return
        val summary = ack.summary
        if (summary == null) {
            refused = refused + (pane to (ack.message ?: "no summary came back"))
            return
        }
        told = told.mapValues { (_, agents) -> agents.map { if (it.pane == pane) it.copy(summary = summary) else it } }
    }

    // The socket an ask went out on is gone, and so is its answer.
    fun dropped() {
        failed = failed + waiting.associateWith { "the connection dropped before it said" }
        waiting = emptySet()
        summarising = emptySet()
    }
}
