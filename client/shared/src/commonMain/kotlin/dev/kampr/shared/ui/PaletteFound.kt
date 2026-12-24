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
import dev.kampr.shared.model.SearchKind
import dev.kampr.shared.theme.Kampr

// Names, or everything the machines can be asked for as well. Offered only where one can.
@Composable
internal fun ReachChoice(search: PaletteSearch) {
    if (!search.reaches) return
    Segmented(
        listOf("Names", "Everywhere"),
        if (search.everywhere) 1 else 0,
        { search.reach(it == 1) },
        Modifier.fillMaxWidth(),
        what = "search",
        compact = true,
    )
}

// What the machines found, a kind at a time below the name matches, filled in once typing pauses.
// `first` is the index the first hit takes in the palette's own selection.
@Composable
internal fun ColumnScope.FoundSections(search: PaletteSearch, first: Int, selected: Int, onPick: (SearchRow) -> Unit) {
    if (search.asked == null && !search.searching) return
    val tokens = Kampr.tokens
    val pad = Modifier.padding(horizontal = 8.dp)
    val rows = search.rows
    for (kind in SearchKind.entries) {
        val total = search.counted(kind) ?: continue
        LabelText("${kind.title} · $total", tokens.type.sectionLabel, tokens.color.mute, pad.padding(top = 6.dp).asHeading())
        rows.forEachIndexed { index, row ->
            if (row.kind == kind) FoundRow(row, first + index == selected) { onPick(row) }
        }
    }
    when {
        search.searching -> KText("Searching…", tokens.type.captionSmall, tokens.color.mute, pad)
        rows.isEmpty() -> KText("Nothing holds that.", tokens.type.captionSmall, tokens.color.mute, pad)
    }
    for (note in search.notes) KText(note, tokens.type.captionSmall, tokens.color.working, pad, maxLines = 2)
}

@Composable
private fun FoundRow(row: SearchRow, selected: Boolean, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    val into = remember { BringIntoViewRequester() }
    LaunchedEffect(selected) { if (selected) into.bringIntoView() }
    val hit = row.hit
    val named = hit.line.isBlank()
    val from = hit.row?.let { "${row.title}:$it" } ?: row.title
    val gone = if (row.kind == SearchKind.Convos) "past" else "ended"
    val said = if (named) from else hit.line.trim()
    val where = listOfNotNull(from.takeUnless { named }, row.machine, gone.takeIf { hit.ended }).joinToString(" · ")
    Column(
        Modifier
            .bringIntoViewRequester(into)
            .fillMaxWidth()
            .let { if (selected) it.background(tokens.color.raise, shape) else it }
            .action("$said, in $where", onClick, shape, role = Role.Button, selected = selected)
            .padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        KText(said, tokens.type.meta, tokens.color.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
        KText(where, tokens.type.micro, tokens.color.mute, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
    }
}
