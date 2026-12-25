package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.PaneInfo
import kotlin.math.abs

private const val FLIP_PX = 48

// A swipe along a pane's title flips to the pane beside it: the one place on a phone's pane screen
// where a sideways drag means nothing else. The grid pans, the strip scrolls and the edges are the
// system's back.
@Composable
internal fun Modifier.flipsTab(tab: List<PaneInfo>, showing: String, onTab: (String) -> Unit): Modifier {
    val at = tab.indexOfFirst { it.id == showing }
    val flip by rememberUpdatedState(onTab)
    if (tab.size < 2 || at < 0) return this
    return pointerInput(tab.map { it.id }, at) {
        var travel = 0f
        detectHorizontalDragGestures(
            onDragStart = { travel = 0f },
            onDragEnd = { if (abs(travel) > FLIP_PX.dp.toPx()) tab.getOrNull(if (travel < 0) at + 1 else at - 1)?.let { flip(it.id) } },
        ) { change, delta ->
            change.consume()
            travel += delta
        }
    }
}

// The panes split beside this one: chips on the line of a desk, rows behind its count everywhere
// else. A phone has room for one grid, so there the tab is flipped along; a desk can draw it whole,
// which `onSideBySide` opens.
internal fun tabExtra(tab: List<PaneInfo>, showing: String, onTab: (String) -> Unit, onSideBySide: (() -> Unit)? = null, onMap: (() -> Unit)? = null): LineExtra? {
    if (tab.size < 2) return null
    val map = "Show a map of this tab's ${tab.size} panes"
    val whole = "Show this tab's ${tab.size} panes side by side"
    return LineExtra(
        words = "${tab.size} panes in this tab",
        draw = {
            Joined(radius = Kampr.tokens.radii.sm) {
                for (pane in tab) TabChip(pane, pane.id == showing, onTab)
                onMap?.let { LineButton(KamprIcons.map, map, it, width = 28.dp, height = CHIP) }
                onSideBySide?.let { LineButton(KamprIcons.mosaic, whole, it, width = 28.dp, height = CHIP) }
            }
        },
        rows = { close ->
            for (pane in tab) {
                val title = paneTitle(pane)
                val here = pane.id == showing
                MenuRow(
                    title,
                    {
                        close()
                        if (!here) onTab(pane.id)
                    },
                    if (here) KamprIcons.done else null,
                    label = "$title, in this tab",
                )
            }
            for ((words, icon, open) in listOf(Triple(map, KamprIcons.map, onMap), Triple(whole, KamprIcons.mosaic, onSideBySide))) {
                if (open == null) continue
                MenuRow(
                    if (open === onMap) "Map" else "Side by side",
                    {
                        close()
                        open()
                    },
                    icon,
                    label = words,
                )
            }
        },
    )
}

private val CHIP = 24.dp

@Composable
private fun TabChip(pane: PaneInfo, here: Boolean, onTab: (String) -> Unit) {
    val tokens = Kampr.tokens
    val title = paneTitle(pane)
    Row(
        Modifier
            .height(CHIP)
            .widthIn(max = 132.dp)
            .background(if (here) tokens.color.raise else tokens.color.surface)
            .action("$title, in this tab", { if (!here) onTab(pane.id) }, role = Role.Tab, selected = here)
            .padding(horizontal = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        StatusMark(statusOf(pane), 6.dp)
        KText(title, tokens.type.meta, if (here) tokens.color.text else tokens.color.dim, maxLines = 1)
    }
}
