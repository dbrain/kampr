package dev.kampr.shared.model

import dev.kampr.shared.wire.NodeInfo

private val LOOPBACK = setOf("localhost", "127.0.0.1", "[::1]", "0.0.0.0")

private fun hostAndPort(authority: String): Pair<String, String?> {
    val close = if (authority.startsWith("[")) authority.indexOf(']') else -1
    val hostEnd = if (close >= 0) close + 1 else authority.indexOf(':').takeIf { it >= 0 } ?: authority.length
    val rest = authority.substring(hostEnd)
    return authority.substring(0, hostEnd) to rest.takeIf { it.startsWith(":") }?.drop(1)
}

// A dev server prints the address it listens on, which names the machine it runs on and so only
// reaches it from that machine (docs/31 §5). Null is a link to open as it is.
fun forwardedPort(link: String, onThatMachine: Boolean): Int? {
    if (onThatMachine) return null
    val scheme = link.substringBefore("://", "").lowercase()
    if (scheme != "http" && scheme != "https") return null
    val authority = link.substringAfter("://").takeWhile { it != '/' && it != '?' && it != '#' }.substringAfterLast('@')
    val (host, port) = hostAndPort(authority)
    if (host.lowercase() !in LOOPBACK) return null
    if (port.isNullOrEmpty() || port.any { !it.isDigit() } || port.length > 5) return null
    return port.toInt().takeIf { it in 1..65535 }
}

// Reaching the node over loopback puts this client on the machine that node calls local. A phone
// never reaches it that way, so every machine is remote from it.
fun runsOn(endpointHost: String?, node: NodeInfo?): Boolean {
    if (endpointHost == null || node?.kind != "local") return false
    return hostAndPort(endpointHost).first.lowercase() in LOOPBACK
}
