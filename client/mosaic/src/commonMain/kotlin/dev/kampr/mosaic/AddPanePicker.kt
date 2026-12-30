package dev.kampr.mosaic

import androidx.compose.runtime.Composable
import dev.kampr.shared.model.Heat
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.Sections
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.PanePicker

@Composable
fun AddPanePicker(
    herd: Herd,
    sections: Sections,
    heat: (String) -> Heat,
    now: Double,
    breakpoint: Breakpoint,
    chosen: List<String>,
    full: Boolean,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
) = PanePicker(
    herd,
    sections,
    heat,
    now,
    breakpoint,
    title = "Add pane",
    subtitle = if (full) "The mosaic is full — remove a pane first" else "${chosen.size} of $MAX_CELLS in the mosaic",
    empty = (if (chosen.isEmpty()) "No panes" else "Every session is in the mosaic").takeIf { !full },
    offers = { !full && it.id !in chosen },
    spoken = { "Add $it, to the mosaic" },
    onPick,
    onDismiss,
)
