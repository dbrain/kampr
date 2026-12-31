package dev.kampr.terminal.view

import androidx.compose.runtime.Composable
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.MenuRow
import dev.kampr.terminal.PaneSession

// Where a hold is said, on the row that opens the panel its off switch is on (ADR 0013).
@Composable
fun ZoomRow(session: PaneSession, onUsed: () -> Unit) {
    val zoom = zoomLabel(session.view.displayZoom)
    val held = session.view.holdsPane
    MenuRow(
        "Zoom · $zoom",
        {
            onUsed()
            session.view.sheetOpen = true
        },
        KamprIcons.zoom,
        label = if (held) "Zoom, currently $zoom, holding this pane at this view's size" else "Zoom, currently $zoom",
        detail = "held".takeIf { held },
    )
}
