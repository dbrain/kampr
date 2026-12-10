package dev.kampr.shared.model

import dev.kampr.shared.util.isoOfUnix
import dev.kampr.shared.wire.ContainerInfo
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.HistoryEntry
import dev.kampr.shared.wire.NativeExit
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.hasTerminal

private fun PaneInfo.live(machine: NodeInfo): Listed {
    val status = statusOf(this)
    val kinds = buildSet {
        if (hasTerminal && !isAgents) add("terminal")
        if (isAgents) add("agent")
        if (status == AgentStatus.Blocked || fleet?.state == "waiting") add("waiting")
        if (status == AgentStatus.Working) add("working")
    }
    return Listed(machine.name, kinds, tags, fleet?.grant, machine.tags)
}

private fun PaneInfo.archived(machine: NodeInfo): Listed = Listed(machine.name, setOfNotNull("ended", "agent".takeIf { isAgents }), tags, fleet?.grant, machine.tags)

private fun ContainerInfo.listed(machine: NodeInfo): Listed = Listed(machine.name, setOf("docker"), machineTags = machine.tags)

// An archived session drawn as the pane it was: a native one as an exited Kampr session, an agent's
// run under its grant. Its exit and its end are the ones the archive recorded.
fun HistoryEntry.asPane(): PaneInfo = PaneInfo(
    id = id,
    nodeId = nodeId,
    label = label,
    title = command,
    cwd = cwd,
    provider = if (kind == "fleet") null else "native",
    sessionId = session.ifEmpty { null },
    fleet = if (kind == "fleet") FleetInfo(cohort ?: session, grant, agentLabel, command.orEmpty(), state = "exited", exitCode = exit.code, signal = exit.signal) else null,
    exited = NativeExit(exit.code, exit.signal),
    updatedAt = isoOfUnix(endedUnix),
    tags = tags,
)

// The herd as the list draws it under a filter. `ended` is the archive the client holds, newest
// first, and is listed only when the filter asks for it.
fun Herd.filtered(filter: Filter, ended: List<PaneInfo>): Herd {
    if (filter.terms.isEmpty()) return this
    val shown = nodes.filter { filter.admitsMachine(it.name, it.tags) }
        .map { node -> node.copy(containers = node.containers.filter { filter.admits(it.listed(node)) }) }
    val byId = shown.associateBy { it.id }
    val live = panes.filter { pane -> byId[pane.nodeId]?.let { filter.admits(pane.live(it)) } == true }
    val archived = if (filter.wantsEnded) ended.filter { pane -> byId[pane.nodeId]?.let { filter.admits(pane.archived(it)) } == true } else emptyList()
    val kept = if (!filter.narrowsContent) {
        shown
    } else {
        val holding = (live.filter { it.fleet == null || it.isAgents } + archived).mapTo(HashSet()) { it.nodeId }
        shown.filter { it.containers.isNotEmpty() || it.id in holding }
    }
    return copy(nodes = kept, panes = live, ended = archived)
}
