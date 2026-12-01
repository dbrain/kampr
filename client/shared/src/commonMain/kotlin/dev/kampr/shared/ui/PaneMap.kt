package dev.kampr.shared.ui

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.model.paints
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.wire.PaneInfo

private const val OWNER = "map"

// The panes a map is drawing, watched for exactly as long as it draws them. A miniature is the live
// grid and a conversation's last line, so it asks for no scrollback and for a transcript only where
// there is no grid. A watch and never a write: nothing here sizes or focuses a pane (ADR 0015).
@Stable
class PaneMap(private val connection: KamprConnection) {
    var panes: List<String> by mutableStateOf(emptyList())
        private set

    val open: Boolean get() = panes.isNotEmpty()

    fun show(tab: List<PaneInfo>) {
        val next = if (tab.size < 2) emptyList() else tab.map { it.id }
        for (gone in panes - next.toSet()) connection.unwatch(gone, OWNER)
        for (pane in tab) {
            if (pane.id in next && pane.id !in panes) connection.watch(pane.id, OWNER, scrollback = false, conversation = !pane.paints)
        }
        panes = next
    }

    fun close() = show(emptyList())
}
