package dev.kampr.web

import androidx.compose.ui.window.ComposeViewport
import dev.kampr.conversation.ConversationSurfaces
import dev.kampr.mosaic.MosaicSurfaces
import dev.kampr.shared.platform.keepTrailingBreaks
import dev.kampr.shared.ui.KamprApp
import dev.kampr.shared.ui.deepLinkOf
import dev.kampr.shared.ui.withoutApproval
import dev.kampr.terminal.TerminalSurfaces
import dev.kampr.terminal.bench.TerminalBenchApp
import dev.kampr.terminal.input.keyTracing
import kotlinx.browser.document
import kotlinx.browser.window

private fun queried(name: String): Boolean = window.location.search.removePrefix("?").split('&').any { it.startsWith("$name=") }

// A pairing code rides in the fragment, never the query: a fragment is not sent to the node, so
// it cannot land in its access log or in the reverse proxy's.
//
// Read once, then taken out of the address bar, with an approval's answer, which a reload would
// otherwise send again. Left there a pairing code is a spent secret sitting in the
// history and in whatever bookmark was made from it, and — because a `pair` fragment forces the
// pairing screen — every later reload of that URL opened on "Point Kampr at a node" on a device
// that was already paired, which is what it looks like to be logged out.
private fun forgetSpentLinks() {
    val search = withoutApproval(window.location.search)
    if (window.location.hash.isEmpty() && search == window.location.search) return
    window.history.replaceState(null, "", window.location.pathname + search)
}

// ConversationSurfaces wraps: it renders the transcript and delegates the terminal and the
// key row to its base, so both halves of the pane are live.
private val surfaces = ConversationSurfaces(TerminalSurfaces())
private val mosaic = MosaicSurfaces()

fun main() {
    val bench = queried("bench")
    keyTracing = queried("keytrace")
    val deepLink = deepLinkOf(window.location.search, window.location.hash)
    forgetSpentLinks()
    keepTrailingBreaks()
    ComposeViewport(document.body!!) {
        if (bench) TerminalBenchApp() else KamprApp(surfaces, deepLink, mosaic)
    }
}
