package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo

private fun openLabel(port: Int, machine: String) = "Open port $port on $machine"

// One chip per port the pane's processes listen on. Nothing is forwarded until one is pressed.
@Composable
fun PortChips(info: PaneInfo?) {
    val forwards = LocalForwards.current
    val browser = LocalUriHandler.current
    if (info == null || info.ports.isEmpty() || !forwards.enabled) return
    val machine = forwards.nameOf(info.nodeId)
    for (port in info.ports) {
        Chip(":$port", selected = false, onClick = { forwards.open(info.nodeId, port, browser) }, label = openLabel(port, machine))
    }
}

// Under a phone's header, which has no room left in its one row.
@Composable
fun PortStrip(info: PaneInfo?, modifier: Modifier = Modifier) {
    if (info == null || info.ports.isEmpty() || !LocalForwards.current.enabled) return
    val tokens = Kampr.tokens
    Row(
        modifier
            .fillMaxWidth()
            .background(tokens.color.bar)
            .edgeBottom()
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        PortChips(info)
    }
}

// A machine listens on more than anybody wants on the menu's first page, so its ports wait a step down.
@Composable
fun NodePortsRow(node: NodeInfo, open: () -> Unit) {
    val ports = if (LocalForwards.current.enabled) node.ports.count { it.forwardable } else 0
    if (ports == 0 && node.addrs.isEmpty()) return
    MenuRow(
        if (ports > 0) "Ports" else "Addresses",
        open,
        KamprIcons.chevronRight,
        label = "Ports and addresses on ${node.name}",
        detail = if (ports > 0) ports.toString() else null,
    )
}

// What listens on the machine that a forward can carry, and where the machine is. Addresses are text to copy, since an
// agent or a phone on the LAN may want the machine itself rather than a forward.
@Composable
fun ColumnScope.NodePorts(node: NodeInfo, close: () -> Unit, back: () -> Unit) {
    val forwards = LocalForwards.current
    val browser = LocalUriHandler.current
    val tokens = Kampr.tokens
    MenuRow("Back", back, KamprIcons.chevronLeft, label = "Back to the menu for ${node.name}")
    val offered = node.ports.filter { it.forwardable }.sortedBy { it.port }
    if (forwards.enabled && offered.isNotEmpty()) {
        KText("Ports", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(start = 20.dp, top = 8.dp, bottom = 2.dp))
        for (listen in offered) {
            MenuRow(
                listen.port.toString(),
                {
                    close()
                    forwards.open(node.id, listen.port, browser)
                },
                KamprIcons.open,
                label = openLabel(listen.port, node.name),
                detail = listen.command,
            )
        }
    }
    if (node.addrs.isNotEmpty()) {
        KText("Addresses", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(start = 20.dp, top = 8.dp, bottom = 2.dp))
        SelectionContainer {
            KText(node.addrs.joinToString("\n"), tokens.type.meta, tokens.color.text, Modifier.padding(horizontal = 20.dp, vertical = 4.dp), maxLines = node.addrs.size)
        }
    }
}
