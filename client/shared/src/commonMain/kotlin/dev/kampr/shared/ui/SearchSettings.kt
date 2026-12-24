package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.SearchPrefs
import dev.kampr.shared.theme.Kampr

private val PAUSES = listOf(150, 300, 600, 1000)
private val SHORTEST = listOf(2, 3, 4, 5)

// Appearance → Search: what Ctrl+K looks through past the names, and how eagerly it asks.
@Composable
fun SearchSettings(search: SearchPrefs, onSearch: (SearchPrefs) -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    Column(modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        LabelText("Search", tokens.type.sectionLabel, tokens.color.mute)
        Toggle(
            search.output,
            "Search what sessions printed",
            "Ctrl+K also looks through the output of Kampr sessions, live and ended, on every machine that offers it.",
        ) { onSearch(search.copy(output = it)) }
        Toggle(
            search.everywhere,
            "Always search everywhere",
            "Ctrl+K opens looking through conversations, live and past, and the files of the repositories your panes are in. Off, it is one press away in the box.",
        ) { onSearch(search.copy(everywhere = it)) }
        KText("Pause before asking", tokens.type.captionSmall, tokens.color.dim)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (ms in PAUSES) {
                Choice("$ms ms", "Ask after $ms milliseconds of no typing", ms == search.pauseMs, Modifier.weight(1f)) { onSearch(search.copy(pauseMs = ms)) }
            }
        }
        KText("Shortest query sent", tokens.type.captionSmall, tokens.color.dim)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (chars in SHORTEST) {
                Choice("$chars", "Search from $chars characters", chars == search.minChars, Modifier.weight(1f)) { onSearch(search.copy(minChars = chars)) }
            }
        }
    }
}
