package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr

@Composable
fun ChordCap(chord: String, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    KText(
        chord,
        tokens.type.meta,
        tokens.color.dim,
        modifier.background(tokens.color.raise, shape).padding(horizontal = 7.dp, vertical = 3.dp),
        maxLines = 1,
    )
}

// What the keys are right now, changed ones included; a command with no key is in the palette.
@Composable
fun KeyboardHelp(deck: CommandDeck) {
    val tokens = Kampr.tokens
    val close = { deck.help = false }
    BottomSheet(Breakpoint.Desktop, close, wideWidth = DIALOG_WIDTH) {
        SheetHeader("Keyboard", null, null, close, compact = true)
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            for (group in CommandGroup.entries) {
                val bound = COMMANDS.filter { it.group == group }.mapNotNull { command -> deck.keys.label(command)?.let { command to it } }
                if (bound.isEmpty()) continue
                LabelText(group.title, tokens.type.captionSmall, tokens.color.mute, Modifier.padding(top = 10.dp))
                for ((command, chord) in bound) {
                    Row(
                        Modifier.fillMaxWidth().named("${command.title}: $chord"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        KText(command.title, tokens.type.body, tokens.color.text, Modifier.weight(1f))
                        ChordCap(chord)
                    }
                }
            }
            KText("Every other command is in the palette: type > to list them.", tokens.type.captionSmall, tokens.color.mute, maxLines = 2)
        }
        SheetActions(
            "Change the keys",
            {
                close()
                deck.run("app.keyboard")
            },
            onCancel = close,
            cancel = "Close",
        )
    }
}
