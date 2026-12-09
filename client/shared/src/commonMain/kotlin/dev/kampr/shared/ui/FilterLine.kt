package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.FilterTerm
import dev.kampr.shared.theme.Kampr

// The one line above the session list while a filter is in force: a chip per term, the standing
// ones dimmed, and Clear for the focus. Nothing at all when none is.
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun FilterLine(modifier: Modifier = Modifier) {
    val io = LocalHerdFilters.current
    val filters = io.filters
    if (!filters.any) return
    val tokens = Kampr.tokens
    FlowRow(
        modifier.fillMaxWidth().group(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        for (term in filters.standing) FilterChip(term, standing = true) { io.drop(term, standing = true) }
        for (term in filters.focus) FilterChip(term, standing = false) { io.drop(term, standing = false) }
        if (filters.focus.isNotEmpty()) {
            Box(
                Modifier.touchable(POINTER_TOUCH).action("Clear the focus", io::clearFocus).padding(horizontal = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                KText("Clear", tokens.type.captionSmall, tokens.color.accent)
            }
        }
    }
}

@Composable
private fun FilterChip(term: FilterTerm, standing: Boolean, onDrop: () -> Unit) {
    val tokens = Kampr.tokens
    val tint = if (standing) tokens.color.mute else tokens.color.text
    Pill(background = if (standing) tokens.color.surface else tokens.color.raise, horizontal = 0.dp, vertical = 0.dp) {
        KText(term.text, tokens.type.meta, tint, Modifier.padding(start = 10.dp))
        GlyphAction(
            KamprIcons.cross,
            if (standing) "Stop always applying ${term.text}" else "Remove ${term.text}",
            tint,
            POINTER_TOUCH,
            chip = 18.dp,
        ) { onDrop() }
    }
}

// What a filter that leaves nothing says, instead of the empty herd's words about the connection.
@Composable
fun NothingMatches(modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    KText("Nothing here matches the filter.", tokens.type.caption, tokens.color.mute, modifier)
}
