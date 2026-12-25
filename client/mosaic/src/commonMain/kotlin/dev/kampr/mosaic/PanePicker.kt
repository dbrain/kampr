package dev.kampr.mosaic

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Heat
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.Sections
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BottomSheet
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.HerdLook
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.NoManage
import dev.kampr.shared.ui.PaneRow
import dev.kampr.shared.ui.SectionTitle
import dev.kampr.shared.ui.SheetHeader
import dev.kampr.shared.ui.paneSpoken

// The sidebar's own list, less what is on the wall already.
@Composable
fun PanePicker(
    herd: Herd,
    sections: Sections,
    heat: (String) -> Heat,
    now: Double,
    breakpoint: Breakpoint,
    chosen: List<String>,
    full: Boolean,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = Kampr.tokens
    val look = when (breakpoint) {
        Breakpoint.Portrait -> HerdLook.Portrait
        Breakpoint.Landscape -> HerdLook.Landscape
        Breakpoint.Desktop -> HerdLook.Sidebar
    }
    val machines = herd.nodes.associate { it.id to it.name }
    val free = if (full) emptyMap() else herd.panes.filterNot { it.id in chosen }.associateBy { it.id }
    val placed = (sections.regulars + sections.moved + sections.quiet).toSet()
    val groups = listOf(
        "Regulars" to sections.regulars,
        "Moved since you looked" to sections.moved,
        "Gone quiet" to sections.quiet,
        "Other sessions" to free.keys.filterNot { it in placed },
    ).map { (title, ids) -> title to ids.mapNotNull(free::get) }.filter { it.second.isNotEmpty() }
    BottomSheet(breakpoint, onDismiss) {
        SheetHeader(
            title = "Add pane",
            subtitle = if (full) "The mosaic is full — remove a pane first" else "${chosen.size} of $MAX_CELLS in the mosaic",
            onBack = null,
            onClose = onDismiss,
            compact = breakpoint == Breakpoint.Landscape,
        )
        CompositionLocalProvider(LocalManage provides NoManage) {
            Column(Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 10.dp, end = 10.dp, bottom = 18.dp)) {
                if (groups.isEmpty() && !full) {
                    KText(if (chosen.isEmpty()) "No panes" else "Every session is in the mosaic", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(horizontal = 10.dp, vertical = 8.dp))
                }
                for ((title, panes) in groups) {
                    SectionTitle(title, Modifier.padding(start = look.inset))
                    for (pane in panes) {
                        PaneRow(
                            pane,
                            now,
                            active = false,
                            place = machines[pane.nodeId],
                            heat = heat(pane.id),
                            height = look.row,
                            spoken = "Add ${paneSpoken(pane, now, heat(pane.id))}, to the mosaic",
                        ) { onPick(pane.id) }
                    }
                }
            }
        }
    }
}
