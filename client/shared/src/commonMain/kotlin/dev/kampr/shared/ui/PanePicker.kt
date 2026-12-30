package dev.kampr.shared.ui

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
import dev.kampr.shared.wire.PaneInfo

// The sidebar's own list, less what `offers` leaves out.
@Composable
fun PanePicker(
    herd: Herd,
    sections: Sections,
    heat: (String) -> Heat,
    now: Double,
    breakpoint: Breakpoint,
    title: String,
    subtitle: String?,
    // What to say when there is nothing to pick, or null to say nothing.
    empty: String?,
    offers: (PaneInfo) -> Boolean,
    spoken: (String) -> String,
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
    val free = herd.panes.filter(offers).associateBy { it.id }
    val placed = (sections.regulars + sections.moved + sections.quiet).toSet()
    val groups = listOf(
        "Regulars" to sections.regulars,
        "Moved since you looked" to sections.moved,
        "Gone quiet" to sections.quiet,
        "Other sessions" to free.keys.filterNot { it in placed },
    ).map { (name, ids) -> name to ids.mapNotNull(free::get) }.filter { it.second.isNotEmpty() }
    BottomSheet(breakpoint, onDismiss) {
        SheetHeader(title, subtitle, onBack = null, onClose = onDismiss, compact = breakpoint == Breakpoint.Landscape)
        CompositionLocalProvider(LocalManage provides NoManage) {
            Column(Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 10.dp, end = 10.dp, bottom = 18.dp)) {
                if (groups.isEmpty() && empty != null) {
                    KText(empty, tokens.type.captionSmall, tokens.color.mute, Modifier.padding(horizontal = 10.dp, vertical = 8.dp), maxLines = 3)
                }
                for ((name, panes) in groups) {
                    SectionTitle(name, Modifier.padding(start = look.inset))
                    for (pane in panes) {
                        PaneRow(
                            pane,
                            now,
                            active = false,
                            place = machines[pane.nodeId],
                            heat = heat(pane.id),
                            height = look.row,
                            spoken = spoken(paneSpoken(pane, now, heat(pane.id))),
                        ) { onPick(pane.id) }
                    }
                }
            }
        }
    }
}
