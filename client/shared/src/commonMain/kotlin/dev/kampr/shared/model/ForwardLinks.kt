package dev.kampr.shared.model

import dev.kampr.shared.wire.NodeInfo

private val LOOPBACK = setOf("localhost", "127.0.0.1", "[::1]", "0.0.0.0")

private fun hostAndPort(authority: String): Pair<String, String?> {
    val close = if (authority.startsWith("[")) authority.indexOf(']') else -1
    val hostEnd = if (close >= 0) close + 1 else authority.indexOf(':').takeIf { it >= 0 } ?: authority.length
    val rest = authority.substring(hostEnd)
    return authority.substring(0, hostEnd) to rest.takeIf { it.startsWith(":") }?.drop(1)
}

// `path` is the path, query and fragment to land on, as the link had them.
data class ForwardTarget(val nodeId: String, val port: Int, val path: String = "/")

// A dev server prints the address it listens on: loopback, which only reaches it from the machine
// that printed it, or one of that machine's LAN addresses, which a phone off the LAN cannot reach
// (docs/31 §5). Either is forwarded to the machine it names, unless this client runs there. Null
// is a link to open as it is.
fun forwardOf(link: String, printedOn: String, nodes: List<NodeInfo>, endpointHost: String?): ForwardTarget? {
    val scheme = link.substringBefore("://", "").lowercase()
    if (scheme != "http" && scheme != "https") return null
    val rest = link.substringAfter("://")
    val authority = rest.takeWhile { it != '/' && it != '?' && it != '#' }
    val tail = rest.substring(authority.length)
    val (host, port) = hostAndPort(authority.substringAfterLast('@'))
    if (port.isNullOrEmpty() || port.any { !it.isDigit() } || port.length > 5) return null
    val number = port.toInt().takeIf { it in 1..65535 } ?: return null
    val bare = host.lowercase().removePrefix("[").removeSuffix("]")
    val machine = when {
        host.lowercase() in LOOPBACK -> printedOn
        else -> nodes.firstOrNull { node -> node.addrs.any { it.lowercase() == bare } }?.id ?: return null
    }
    if (runsOn(endpointHost, nodes.firstOrNull { it.id == machine })) return null
    return ForwardTarget(machine, number, if (tail.startsWith("/")) tail else "/$tail")
}

// Reaching the node over loopback puts this client on the machine that node calls local. A phone
// never reaches it that way, so every machine is remote from it.
fun runsOn(endpointHost: String?, node: NodeInfo?): Boolean {
    if (endpointHost == null || node?.kind != "local") return false
    return hostAndPort(endpointHost).first.lowercase() in LOOPBACK
}
