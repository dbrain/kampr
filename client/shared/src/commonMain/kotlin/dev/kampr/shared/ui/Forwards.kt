package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import dev.kampr.shared.model.ForwardTarget
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.forwardOf
import dev.kampr.shared.platform.ReservedTab
import dev.kampr.shared.platform.reserveTab
import dev.kampr.shared.wire.PaneInfo

// docs/31. `enabled` is the connected node's `caps.forward`; without it nothing here is offered.
interface Forwards {
    val enabled: Boolean get() = false

    fun nameOf(nodeId: String): String = nodeId

    // Where a link printed on `nodeId` should be opened through, or null to open it as it is.
    fun targetOf(nodeId: String, link: String): ForwardTarget? = null

    fun open(nodeId: String, port: Int, browser: UriHandler) = Unit
}

private object NoForwards : Forwards

val LocalForwards = staticCompositionLocalOf<Forwards> { NoForwards }

internal class AppForwards(
    private val state: AppState,
    override val enabled: Boolean,
    private val reserve: () -> ReservedTab? = ::reserveTab,
) : Forwards {
    private fun node(nodeId: String) = state.store.herd.value.nodes.firstOrNull { it.id == nodeId }

    override fun nameOf(nodeId: String): String = node(nodeId)?.name ?: nodeId

    override fun targetOf(nodeId: String, link: String): ForwardTarget? = if (enabled) forwardOf(link, nodeId, state.store.herd.value.nodes, state.endpoint?.host) else null

    override fun open(nodeId: String, port: Int, browser: UriHandler) {
        if (!enabled) return
        val tab = reserve()
        state.forward(nodeId, port, { url -> if (tab != null) tab.go(url) else browser.openUri(url) }, { tab?.close() })
    }
}

// The forward lands on `/`: the URL the node mints already carries a path of its own, the ticket's.
@Composable
private fun ForwardedLinks(info: PaneInfo?, content: @Composable () -> Unit) {
    val forwards = LocalForwards.current
    val browser = LocalUriHandler.current
    val nodeId = info?.nodeId
    if (nodeId == null || !forwards.enabled) return content()
    val handler = remember(nodeId, forwards, browser) {
        object : UriHandler {
            override fun openUri(uri: String) {
                val target = forwards.targetOf(nodeId, uri) ?: return browser.openUri(uri)
                forwards.open(target.nodeId, target.port, browser)
            }
        }
    }
    CompositionLocalProvider(LocalUriHandler provides handler, content = content)
}

// Every root wraps its surfaces in this, so a link pressed in any of them knows its pane's machine.
internal class ForwardingSurfaces(private val base: PaneSurfaces) : PaneSurfaces by base {
    @Composable
    override fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier) = ForwardedLinks(info) { base.Terminal(pane, info, modifier) }

    @Composable
    override fun Conversation(pane: PaneState, info: PaneInfo?, modifier: Modifier) = ForwardedLinks(info) { base.Conversation(pane, info, modifier) }
}
