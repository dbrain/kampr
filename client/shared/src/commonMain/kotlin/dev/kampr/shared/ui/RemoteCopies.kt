package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.formatBytes
import dev.kampr.shared.platform.LocalClipboardWrite
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.theme.Kampr
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val KEY_ON = "clipboard.remote"
private const val SAID_MS = 2_500L
private const val OFFERED_MS = 20_000L

// What a program on some machine copied, on its way to this device's clipboard (docs/34). The node
// sends it to one device; a page nobody can see is not that device any more, and drops it.
@Stable
class RemoteCopies(private val prefs: Prefs = MemoryPrefs()) {
    enum class Went { Arriving, Written, Refused, TooLarge }

    // Not a data class: the same words copied twice are two copies.
    class Copy(val machine: String, val text: String?, val bytes: Long)

    var on: Boolean by mutableStateOf(prefs.get(KEY_ON) != "0")
        private set
    var copy: Copy? by mutableStateOf(null)
        private set
    var went: Went by mutableStateOf(Went.Arriving)
        private set

    fun use(next: Boolean) {
        on = next
        prefs.set(KEY_ON, if (next) null else "0")
    }

    fun arrived(machine: String, text: String?, bytes: Long, shown: Boolean) {
        if (!on || !shown) return
        copy = Copy(machine, text, bytes)
        went = if (text == null) Went.TooLarge else Went.Arriving
    }

    fun wrote(which: Copy, written: Boolean) {
        if (which === copy) went = if (written) Went.Written else Went.Refused
    }

    // Words of this device's own, about a copy made on it.
    var note: String? by mutableStateOf(null)
        private set

    fun say(words: String?) {
        note = words
    }

    fun over(which: Copy) {
        if (which === copy) copy = null
    }
}

// Says a copy was made, from wherever on the screen it was.
val LocalSay: ProvidableCompositionLocal<(String) -> Unit> = staticCompositionLocalOf { {} }

// A browser may take a clipboard write only from a press, so a refusal turns into one.
@Composable
internal fun BoxScope.CopiedNotice(copies: RemoteCopies) {
    val copy = copies.copy ?: return SaidNotice(copies)
    val went = copies.went
    val clipboard = LocalClipboard.current
    val write = LocalClipboardWrite.current
    val scope = rememberCoroutineScope()
    LaunchedEffect(copy, went) {
        if (went == RemoteCopies.Went.Arriving) {
            copies.wrote(copy, write(clipboard, copy.text.orEmpty()))
        } else {
            delay(if (went == RemoteCopies.Went.Written) SAID_MS else OFFERED_MS)
            copies.over(copy)
        }
    }
    val said = when (went) {
        RemoteCopies.Went.Arriving -> return
        RemoteCopies.Went.Written -> "Copied from ${copy.machine}"
        RemoteCopies.Went.Refused -> "${copy.machine} copied ${formatBytes(copy.bytes)}"
        RemoteCopies.Went.TooLarge -> "${copy.machine} copied ${formatBytes(copy.bytes)}, too much to send"
    }
    CopyPill(said) {
        if (went == RemoteCopies.Went.Refused) {
            Chip("Copy", true, { scope.launch { copies.wrote(copy, write(clipboard, copy.text.orEmpty())) } }, label = "Copy it to this device")
        }
    }
}

@Composable
private fun BoxScope.SaidNotice(copies: RemoteCopies) {
    val note = copies.note ?: return
    LaunchedEffect(note) {
        delay(SAID_MS)
        copies.say(null)
    }
    CopyPill(note)
}

@Composable
private fun BoxScope.CopyPill(said: String, beside: @Composable () -> Unit = {}) {
    val tokens = Kampr.tokens
    val place = Modifier.align(Alignment.TopCenter).absolutePadding(left = 12.dp, top = 12.dp + LocalSafeArea.current.top, right = 12.dp)
    Pill(place.announce(said), background = tokens.color.raise) {
        IconGlyph(KamprIcons.copyText, 13.dp, tokens.color.accent)
        KText(said, tokens.type.badge, tokens.color.text)
        beside()
    }
}

@Composable
internal fun ClipboardSettings(copies: RemoteCopies, modifier: Modifier = Modifier) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        LabelText("Clipboard", Kampr.tokens.type.sectionLabel, Kampr.tokens.color.mute)
        Toggle(
            copies.on,
            "Take what programs copy",
            "A /copy in Claude, or a yank in vim, lands on this device while you are looking at its pane.",
            copies::use,
        )
    }
}
