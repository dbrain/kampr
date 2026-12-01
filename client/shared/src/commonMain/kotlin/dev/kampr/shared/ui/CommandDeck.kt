package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import dev.kampr.shared.platform.MemoryPrefs

// What the surface on screen does for a command only it can carry out. The last one composed wins,
// and a command nothing on screen answers is not offered.
class CommandHooks {
    private class Hook(val id: String, val action: () -> Unit)

    private val live = mutableStateListOf<Hook>()

    operator fun get(id: String): (() -> Unit)? = live.lastOrNull { it.id == id }?.action

    internal fun add(id: String, action: () -> Unit): () -> Unit {
        val hook = Hook(id, action)
        live.add(hook)
        return { live.remove(hook) }
    }
}

class CommandDeck(
    val app: AppState? = null,
    val mosaic: Boolean = false,
    val keys: KeyBindings = KeyBindings(app?.prefs ?: MemoryPrefs()),
) {
    val hooks = CommandHooks()

    // What the palette opens on, or null while it is closed.
    var palette: String? by mutableStateOf(null)

    val openPalette: () -> Unit = { palette = "" }

    var help: Boolean by mutableStateOf(false)

    // Set while a chord is being recorded, when every key is the recorder's and none is a command.
    var recording: ((Chord) -> Unit)? by mutableStateOf(null)

    // A phone with no keyboard is offered the commands by tap and nothing about keys.
    var keyboard: Boolean by mutableStateOf(true)

    fun offered(): List<Command> = COMMANDS.filter { it.act(this) != null }

    fun run(id: String): Boolean {
        val act = commandOf(id)?.act(this) ?: return false
        act()
        return true
    }

    private var taken: Chord? = null

    // Held down, a chord does its command once and is kept from whatever has the keyboard, unless it
    // is one that steps.
    fun press(chord: Chord, repeat: Boolean = false): Boolean {
        if (repeat) {
            if (chord != taken) return false
            if (recording == null) keys.commandFor(chord)?.takeIf { it.steps }?.let { run(it.id) }
            return true
        }
        val took = take(chord)
        taken = chord.takeIf { took }
        return took
    }

    private fun take(chord: Chord): Boolean {
        recording?.let {
            it(chord)
            return true
        }
        return keys.commandFor(chord)?.let { run(it.id) } == true
    }
}

val LocalCommandDeck = staticCompositionLocalOf { CommandDeck() }

@Composable
fun CommandHook(id: String, enabled: Boolean = true, action: () -> Unit) {
    val hooks = LocalCommandDeck.current.hooks
    val latest by rememberUpdatedState(action)
    if (!enabled) return
    DisposableEffect(hooks, id) {
        val remove = hooks.add(id) { latest() }
        onDispose { remove() }
    }
}
