package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.hasTerminal
import dev.kampr.shared.wire.workspaceIdOf

@Immutable
data class Herd(
    val nodes: List<NodeInfo> = emptyList(),
    val panes: List<PaneInfo> = emptyList(),
    val stale: Boolean = false,
    val known: Boolean = false,
    // Archived sessions a filter asked for (docs/30), listed after each machine's live panes in the
    // order given. Never part of the herd the node sent.
    val ended: List<PaneInfo> = emptyList(),
) {
    fun applyPatch(patch: ServerMsg.HerdPatch): Herd {
        val nodeById = nodes.associateByTo(LinkedHashMap()) { it.id }
        val paneById = panes.associateByTo(LinkedHashMap()) { it.id }
        for (n in patch.added.nodes + patch.changed.nodes) nodeById[n.id] = n
        for (p in patch.added.panes + patch.changed.panes) paneById[p.id] = p
        for (id in patch.removedIds) {
            nodeById.remove(id)
            paneById.remove(id)
        }
        val survivingNodes = nodeById.values.toList()
        val nodeIds = survivingNodes.map { it.id }.toSet()
        return copy(
            nodes = survivingNodes,
            panes = paneById.values.filter { it.nodeId in nodeIds || nodeIds.isEmpty() },
            stale = false,
            known = true,
        )
    }
}

@Immutable
data class NodeGroup(val node: NodeInfo, val panes: List<PaneInfo>, val children: List<NodeGroup> = emptyList()) {
    // A shell into one of this node's containers is listed here and, in the containers area,
    // nested under that container as well: the terminals area is every terminal the host can open.
    val terminals: List<PaneInfo> get() = panes.filter { it.hasTerminal && !it.isAgents }

    // Conversations no terminal is showing: a muffit daggit's wake, a muffit session the web UI or
    // the + sheet started in the background (docs/18), and a headless Claude (docs/21). An agent's
    // runs (docs/28) are here too: they have terminals, and none of them is on the desk.
    val background: List<PaneInfo> get() = panes.filter { !it.hasTerminal || it.isAgents }

    val agents: List<AgentRuns> get() = panes.filter { it.isAgents }
        .groupBy { it.fleet!!.grant!! to it.fleet.label }
        .map { (agent, runs) -> AgentRuns(agent.first, agent.second, runs) }
}

// One agent's runs on one machine: the grant it holds and the session label of its socket.
@Immutable
data class AgentRuns(val grant: String, val label: String?, val runs: List<PaneInfo>) {
    val name: String get() = label?.let { "$grant · $it" } ?: grant
    val running: Int get() = runs.count { run -> run.fleet?.let { !it.isFinished && !it.isIdle } == true }
    val fold: Fold get() = Fold.agents(grant, label)
}

val PaneInfo.isAgents: Boolean get() = fleet?.isAgents == true

// The pane a `managed` ack's `id` stands for, once the herd patch carrying it has arrived.
//
// The ack names whatever herdr created — a workspace for `workspace.create` and both `worktree`
// ops, a tab for `tab.create`, a pane for `pane.split` — and only the last of those is something a
// client can open. A container is opened by opening the pane inside it, and a pane id carries its
// workspace but never its tab (see `PaneInfo`), so the tab has to be matched on the field the node
// sends beside the label rather than derived from the id.
//
// Null while the patch has not landed yet, which is the ordinary case for the first look: the ack
// comes back on the socket before the sweep that finds the pane.
fun Herd.createdPane(id: String): PaneInfo? {
    panes.firstOrNull { it.id == id }?.let { return it }
    return panes.firstOrNull { it.tabId == id }
        ?: panes.firstOrNull { it.workspaceKey == id }
}

// Herdr's workspace is in its pane ids and a Kampr session's is not: one in no workspace has none,
// rather than the `<node>/n` a herdr id's grammar would make of it.
val PaneInfo.workspaceKey: String? get() = workspaceId ?: if (provider == null && hasTerminal) workspaceIdOf(id) else null

enum class AgentStatus { Idle, Working, Blocked, Done, Unknown }

fun statusOf(pane: PaneInfo): AgentStatus = when (pane.agentStatus) {
    "idle" -> AgentStatus.Idle
    "working" -> AgentStatus.Working
    "blocked" -> AgentStatus.Blocked
    "done" -> AgentStatus.Done
    else -> AgentStatus.Unknown
}

// **Fleet runs are not on the operator's desk and must not be listed as if they were.** They are
// ptys the node forked for one command, with no workspace and no place in anyone's layout; they
// belong to their cohort and are reached from the fleet board. An agent's runs belong to the agent,
// and are listed with the machine they run on.
fun Herd.groups(): List<NodeGroup> {
    val byNode = panes.filter { it.fleet == null || it.isAgents }.groupBy { it.nodeId }
    val endedByNode = ended.groupBy { it.nodeId }
    return orderedNodes().map { NodeGroup(it, byNode[it.id].orEmpty().sortedWith(paneOrder) + endedByNode[it.id].orEmpty()) }
}

// Kept in step with `NodeEntry::cmp_listed`, which MachineOrderTest and its Rust twin both pin.
private val nodeOrder = compareBy<NodeInfo>({ it.order ?: Int.MAX_VALUE }, { it.kind != "local" }, { it.name.lowercase() }, { it.id })

fun Herd.orderedNodes(): List<NodeInfo> = nodes.sortedWith(nodeOrder)

// The order to send for one machine stepping `by` places among those standing on their own, or null
// where it cannot: it is at that end, or it hangs under the host that adopted it.
fun Herd.moved(nodeId: String, by: Int): List<String>? {
    val ids = nodes.mapTo(HashSet()) { it.id }
    val order = orderedNodes().filter { it.parent !in ids || it.parent == it.id }.mapTo(ArrayList()) { it.id }
    val at = order.indexOf(nodeId).takeIf { it >= 0 } ?: return null
    val to = (at + by).takeIf { it in order.indices } ?: return null
    order[at] = order[to].also { order[to] = nodeId }
    return order
}

// The herd as it is drawn: a node a host adopted into one of its containers (docs/19) hangs under
// that host rather than standing beside it. A parent that is not in the herd, or a loop, leaves the
// node at the top, which is where an older client shows it anyway.
fun Herd.tree(): List<NodeGroup> {
    val flat = groups()
    val ids = flat.mapTo(HashSet()) { it.node.id }
    val byParent = flat.filter { it.node.parent in ids && it.node.parent != it.node.id }.groupBy { it.node.parent!! }
    val placed = HashSet<String>()
    fun build(group: NodeGroup): NodeGroup {
        placed += group.node.id
        val kids = byParent[group.node.id].orEmpty().filter { it.node.id !in placed }
        kids.forEach { placed += it.node.id }
        return group.copy(children = kids.map(::build))
    }
    val roots = flat.filter { it.node.parent !in ids || it.node.parent == it.node.id }.map(::build).toMutableList()
    for (group in flat) if (group.node.id !in placed) roots += build(group)
    return roots
}

private val paneOrder = compareBy<PaneInfo>(
    { statusRank(statusOf(it)) },
    { it.workspace ?: "" },
    { it.id },
)

// Herdr's own rollup order. `done` outranks `working` because herdr only ever synthesises it for
// a pane that went working -> idle while *unfocused*: an unread marker, and a finished turn
// nobody has seen wants the operator more than one still running does. Kept in step with
// `sidebar.rs`'s `rank`, which PaneOrderTest and its Rust twin both pin.
internal fun statusRank(status: AgentStatus): Int = when (status) {
    AgentStatus.Blocked -> 0
    AgentStatus.Done -> 1
    AgentStatus.Working -> 2
    AgentStatus.Idle -> 3
    AgentStatus.Unknown -> 4
}

// A pane that has left the herd, and which half of it left. A shell that exits takes its pane with
// it; a node that goes takes every pane it had. Both leave the screen sitting on the last grid the
// pane printed, and the operator is owed the difference — one of them is over, the other may be
// back on its own.
//
// Only a herd that has arrived and is current can say a pane is absent. Before the first one there
// is nothing to be absent from, and a stale herd is the last one that arrived rather than a
// statement about now — reading absence out of either would report a shell closed every time the
// socket dropped, which is the reassuring-lie shape this project has paid for before.
enum class PaneGone { Shell, Node }

fun Herd.gone(paneId: String): PaneGone? = when {
    !known || stale -> null
    panes.any { it.id == paneId } -> null
    nodes.any { it.id == paneId.substringBefore('/') } -> PaneGone.Shell
    else -> PaneGone.Node
}

// A pane the operator saw whose shell has since ended. Only a seen pane can have closed: one not yet
// in the herd is still arriving. A node whose herdr went down takes every pane off the herd while the
// node itself stays, which `gone` cannot tell from each shell exiting, so the node must be serving.
fun Herd.closed(paneId: String, seen: Boolean, lastSeen: PaneInfo?): Boolean = seen &&
    gone(paneId) == PaneGone.Shell &&
    nodes.firstOrNull { it.id == paneId.substringBefore('/') }?.serves(lastSeen) == true

fun paneTitle(pane: PaneInfo): String = Naming.default.render(fieldsOf(pane, pane.title))
