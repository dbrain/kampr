package dev.kampr.shared.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.Prefs
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonPrimitive

private const val KEY_BINDINGS = "keys"

sealed interface Binding {
    data object Done : Binding
    data class Refused(val why: String) : Binding
    data class Taken(val by: Command) : Binding
}

// Only what was changed from the defaults is kept, so a default that moves in a later build moves
// for everyone who never touched it.
class KeyBindings(private val prefs: Prefs, val platform: KeyPlatform = keyPlatform()) {
    private var overrides: Map<String, Chord?> by mutableStateOf(decode(prefs.get(KEY_BINDINGS)))

    fun chord(command: Command): Chord? = if (command.id in overrides) overrides[command.id] else command.default

    fun label(command: Command): String? = chord(command)?.label(platform)

    fun changed(command: Command): Boolean = command.id in overrides

    val anyChanged: Boolean get() = overrides.isNotEmpty()

    fun commandFor(chord: Chord): Command? = COMMANDS.filter { chord(it) == chord }.let { bound -> bound.firstOrNull(::changed) ?: bound.firstOrNull() }

    fun conflicts(command: Command): List<Command> {
        val chord = chord(command) ?: return emptyList()
        return COMMANDS.filter { it.id != command.id && chord(it) == chord }
    }

    fun bind(command: Command, chord: Chord, take: Boolean = false): Binding {
        chordRefusal(chord, platform)?.let { return Binding.Refused(it) }
        val others = COMMANDS.filter { it.id != command.id && chord(it) == chord }
        if (others.isNotEmpty() && !take) return Binding.Taken(others.first())
        keep(overrides + others.associate { it.id to null } + (command.id to chord))
        return Binding.Done
    }

    fun clear(command: Command) = keep(overrides + (command.id to null))

    fun reset(command: Command) = keep(overrides - command.id)

    fun resetAll() = keep(emptyMap())

    private fun keep(next: Map<String, Chord?>) {
        overrides = next.filter { (id, chord) -> commandOf(id)?.let { it.default != chord } == true }
        prefs.set(KEY_BINDINGS, encode(overrides))
    }

    private fun encode(from: Map<String, Chord?>): String? = from.takeIf { it.isNotEmpty() }
        ?.let { JsonObject(it.mapValues { (_, chord) -> JsonPrimitive(chord?.encode().orEmpty()) }).toString() }

    private fun decode(saved: String?): Map<String, Chord?> {
        val stored = saved?.let { runCatching { Json.parseToJsonElement(it) as JsonObject }.getOrNull() } ?: return emptyMap()
        val kept = HashMap<String, Chord?>()
        for ((id, value) in stored) {
            val command = commandOf(id) ?: continue
            val text = runCatching { value.jsonPrimitive.takeIf { it.isString }?.content }.getOrNull() ?: continue
            val chord = if (text.isEmpty()) null else parseChord(text)?.takeIf { chordRefusal(it, platform) == null } ?: continue
            if (chord != command.default) kept[id] = chord
        }
        return kept
    }
}
