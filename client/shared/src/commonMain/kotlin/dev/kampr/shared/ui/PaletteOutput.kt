package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr

// Ctrl+K's "In output": lines Kampr sessions printed, below the name matches, filled in once typing
// pauses. `first` is the index the first hit takes in the palette's own selection.
@Composable
internal fun ColumnScope.OutputSection(output: PaletteOutput, first: Int, selected: Int, onPick: (OutputRow) -> Unit) {
    if (output.asked == null && !output.searching) return
    val tokens = Kampr.tokens
    val pad = Modifier.padding(horizontal = 8.dp)
    LabelText("In output", tokens.type.sectionLabel, tokens.color.mute, pad.padding(top = 6.dp).asHeading())
    val rows = output.rows
    rows.forEachIndexed { index, row -> HitRow(row, first + index == selected) { onPick(row) } }
    when {
        output.searching -> KText("Searching…", tokens.type.captionSmall, tokens.color.mute, pad)
        rows.isEmpty() -> KText("No session printed that.", tokens.type.captionSmall, tokens.color.mute, pad)
    }
    for (note in output.notes) KText(note, tokens.type.captionSmall, tokens.color.working, pad, maxLines = 2)
}

@Composable
private fun HitRow(row: OutputRow, selected: Boolean, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    val into = remember { BringIntoViewRequester() }
    LaunchedEffect(selected) { if (selected) into.bringIntoView() }
    val where = listOfNotNull(row.title, row.machine, "ended".takeIf { row.hit.ended }).joinToString(" · ")
    Column(
        Modifier
            .bringIntoViewRequester(into)
            .fillMaxWidth()
            .let { if (selected) it.background(tokens.color.raise, shape) else it }
            .action("${row.hit.line.trim()}, in $where", onClick, shape, role = Role.Button, selected = selected)
            .padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        KText(row.hit.line.trim(), tokens.type.meta, tokens.color.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
        KText(where, tokens.type.micro, tokens.color.mute, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
    }
}
