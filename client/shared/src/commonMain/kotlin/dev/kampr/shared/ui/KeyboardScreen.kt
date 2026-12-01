package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr

// A chord somebody else has, waiting to be told which of the two keeps it.
private data class Claim(val command: Command, val chord: Chord, val by: Command)

@Composable
fun KeyboardScreen(deck: CommandDeck, onBack: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val keys = deck.keys
    var query by remember { mutableStateOf("") }
    var recording by remember { mutableStateOf<Command?>(null) }
    var refusal by remember { mutableStateOf<String?>(null) }
    var claim by remember { mutableStateOf<Claim?>(null) }

    fun record(command: Command?) {
        recording = command
        refusal = null
        claim = null
        deck.recording = command?.let {
            { chord ->
                if (chord == Chord("escape")) {
                    record(null)
                } else {
                    when (val bound = keys.bind(it, chord)) {
                        Binding.Done -> record(null)

                        is Binding.Refused -> refusal = bound.why

                        is Binding.Taken -> {
                            record(null)
                            claim = Claim(it, chord, bound.by)
                        }
                    }
                }
            }
        }
    }
    DisposableEffect(deck) { onDispose { deck.recording = null } }

    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 20.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            BackAction("Back", onBack)
            KText("Keyboard", tokens.type.screenTitle, tokens.color.text, Modifier.weight(1f).asHeading())
            if (keys.anyChanged) {
                QuietAction(
                    "Reset all",
                    {
                        record(null)
                        keys.resetAll()
                    },
                    Modifier.widthIn(min = 92.dp),
                    label = "Put every key back to its default",
                )
            }
        }
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).widthIn(max = 620.dp).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(7.dp),
        ) {
            KField("Search commands and keys", query, label = "Search the commands", onText = { query = it })
            if (keys.platform.browser) {
                KText(
                    "The browser keeps its own keys, such as ${Chord("t", mod = true).label(keys.platform)}, ${Chord("w", mod = true).label(keys.platform)} " +
                        "and ${Chord("1", mod = true).label(keys.platform)} to 9, and never gives them to a page.",
                    tokens.type.captionSmall,
                    tokens.color.mute,
                    maxLines = 3,
                )
            }
            val found = COMMANDS.filter { command -> matches(query, command, keys.label(command)) }
            if (found.isEmpty()) KText("Nothing matches.", tokens.type.caption, tokens.color.mute)
            for (group in CommandGroup.entries) {
                val mine = found.filter { it.group == group }
                if (mine.isEmpty()) continue
                LabelText(group.title, tokens.type.captionSmall, tokens.color.mute, Modifier.padding(start = 4.dp, top = 10.dp))
                for (command in mine) {
                    CommandRow(command, keys, recording == command, refusal, claim?.takeIf { it.command == command }, ::record) { claimed ->
                        keys.bind(claimed.command, claimed.chord, take = true)
                        claim = null
                    }
                }
            }
        }
    }
}

private fun matches(query: String, command: Command, chord: String?): Boolean {
    val text = listOfNotNull(command.title, command.group.title, command.words, chord).joinToString(" ").lowercase()
    return query.lowercase().split(' ').all { it in text }
}

@Composable
private fun ColumnScope.CommandRow(
    command: Command,
    keys: KeyBindings,
    recording: Boolean,
    refusal: String?,
    claim: Claim?,
    onRecord: (Command?) -> Unit,
    onTake: (Claim) -> Unit,
) {
    val tokens = Kampr.tokens
    val chord = keys.label(command)
    Surface(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 9.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                KText(command.title, tokens.type.body, tokens.color.text, Modifier.weight(1f).named("${command.title}: ${chord ?: "no key"}"))
                if (chord != null && !recording) ChordCap(chord)
            }
            if (recording) {
                Recorder(refusal, command) { onRecord(null) }
            } else {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    QuietAction(if (chord == null) "Set" else "Change", { onRecord(command) }, label = "Record a key for ${command.title}")
                    if (chord != null) QuietAction("Clear", { keys.clear(command) }, label = "Leave ${command.title} with no key")
                    if (keys.changed(command)) QuietAction("Reset", { keys.reset(command) }, label = "Put back the default key for ${command.title}")
                }
            }
            if (claim != null) {
                val said = "${claim.chord.label(keys.platform)} is already ${claim.by.title}."
                KText(said, tokens.type.captionSmall, tokens.color.blocked, Modifier.announce(said, urgent = true))
                QuietAction("Use it here instead", { onTake(claim) }, label = "Take the key from ${claim.by.title} for ${command.title}")
            }
            keys.conflicts(command).takeIf { it.isNotEmpty() }?.let { others ->
                KText("The same key as ${others.joinToString { it.title }}.", tokens.type.captionSmall, tokens.color.blocked)
            }
        }
    }
}

@Composable
private fun Recorder(refusal: String?, command: Command, onCancel: () -> Unit) {
    val tokens = Kampr.tokens
    val focus = remember { FocusRequester() }
    LaunchedEffect(focus) { focus.requestFocus() }
    Row(
        Modifier.fillMaxWidth().focusRequester(focus).focusable(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        KText(
            refusal ?: "Press the keys. Esc cancels.",
            tokens.type.captionSmall,
            if (refusal == null) tokens.color.accent else tokens.color.blocked,
            Modifier.weight(1f).announce(refusal ?: "Press the keys for ${command.title}. Escape cancels."),
            maxLines = 3,
        )
        QuietAction("Cancel", onCancel, label = "Stop recording a key")
    }
}
