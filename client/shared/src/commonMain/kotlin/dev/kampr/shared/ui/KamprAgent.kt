package dev.kampr.shared.ui

import dev.kampr.shared.model.workspaceKey
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.SplitDirection

// On its own it says where rather than naming the pane: a node up to 0.1.165 splits whatever pane
// `at` names. The workspace goes without its node, which those nodes would read as a new one's name.
internal fun kamprAgent(nodeId: String, kind: String, pane: PaneInfo?, beside: Boolean, args: List<String>): ManageOp.AgentStart = when {
    pane == null -> ManageOp.AgentStart(kind = kind, node = nodeId, args = args)
    beside -> ManageOp.AgentStart(kind = kind, at = pane.id, args = args, direction = SplitDirection.Right)
    else -> ManageOp.AgentStart(kind = kind, node = nodeId, args = args, workspace = pane.workspaceKey?.substringAfter('/'), cwd = pane.cwd)
}
