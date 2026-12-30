package dev.kampr.shared.ui

import io.ktor.http.decodeURLQueryComponent

data class DeepLink(
    val theme: String? = null,
    val mode: String? = null,
    val screen: String? = null,
    val view: String? = null,
    val pane: String? = null,
    // Carried in the fragment of a scanned pairing link, so it never reaches the node's logs or
    // any proxy in front of it. It arms the field; redeeming it is still a deliberate tap.
    val pair: String? = null,
    // An approval notification's tap. With a decision the app sends it over its own socket once
    // connected.
    val approval: String? = null,
    val decision: String? = null,
)

// A screen as a link or a notification names it.
internal fun screenNamed(name: String?): Screen? = when (name) {
    "setup" -> Screen.Setup
    "devices" -> Screen.Devices
    "agents" -> Screen.Agents
    "appearance" -> Screen.Appearance
    "notifications" -> Screen.Notifications
    "keyboard" -> Screen.Keyboard
    "automations" -> Screen.Automations
    "pulls" -> Screen.Pulls
    "herd" -> Screen.Herd
    else -> null
}

private val APPROVAL_KEYS = setOf("approval", "decision")

private fun pairs(source: String): List<Pair<String, String>> = source.split('&')
    .mapNotNull { it.split('=', limit = 2).takeIf { parts -> parts.size == 2 } }
    .map { (key, value) -> key to value.decodeURLQueryComponent() }

fun deepLinkOf(search: String, hash: String): DeepLink {
    val query = pairs(search.removePrefix("?")).toMap()
    val fragment = pairs(hash.removePrefix("#")).toMap()
    return DeepLink(
        theme = query["theme"],
        mode = query["mode"],
        screen = query["screen"],
        view = query["view"],
        pane = query["pane"],
        pair = fragment["pair"],
        approval = query["approval"],
        decision = query["decision"],
    )
}

fun withoutApproval(search: String): String {
    val kept = search.removePrefix("?").split('&').filter { it.isNotEmpty() && it.substringBefore('=') !in APPROVAL_KEYS }
    return if (kept.isEmpty()) "" else kept.joinToString("&", prefix = "?")
}
