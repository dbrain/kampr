package dev.kampr.terminal.input

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.terminal.guard.SubmitGuard

private const val PASTE_START = "\u001b[200~"
private const val PASTE_END = "\u001b[201~"

// A paste with no line terminator lands on the input line and is caught at the Enter that follows
// it; only a paste that carries its own submit can run on arrival, so only that one is inspected
// here. Guarding both would confirm the same command twice.
private fun pasteBody(text: String): String? {
    if (!text.startsWith(PASTE_START)) return null
    val end = text.indexOf(PASTE_END)
    val body = if (end < 0) text.substring(PASTE_START.length) else text.substring(PASTE_START.length, end)
    return body.takeIf { it.contains('\n') || it.contains('\r') }
}

// One whole paste and nothing else, which is what the node may frame again for the program in the
// pane. A paste that left in one write with keystrokes beside it goes framed and unmarked, as
// every paste did before the mark.
private fun onePaste(text: String): Boolean = text.startsWith(PASTE_START) && text.indexOf(PASTE_END) == text.length - PASTE_END.length

private const val SHIFTED_UNSHIFTED = "`1234567890-=[]\\;',./"
private const val SHIFTED_SHIFTED = "~!@#\$%^&*()_+{}|:\"<>?"

// Everything leaves as input.text. b64 exists on the wire for control characters, but every
// sequence the key row produces is UTF-8-safe, so text is the one path (#9).
class InputSink(
    private val paneId: String,
    private val io: PaneIo,
    val latches: Latches,
    private val guard: SubmitGuard? = null,
    private val trace: KeyTrace? = null,
    private val typed: (String) -> Unit = {},
) {
    // Every byte that reaches the pane without passing through the IME's own buffer: a cap on the
    // key row, a paste, a submit the guard held and then let go. The hidden field mirrors the
    // pane's input line so a soft keyboard can read it back and correct against it, and after one
    // of these it no longer does — so it is told to let go of the line rather than to go on
    // offering a word for a caret that has moved.
    var offField by mutableStateOf(0)
        private set

    private fun elsewhere() {
        offField++
    }

    // Every byte that actually left for the pane, counted. Two surfaces owe an answer to "the
    // operator has just typed into this pane" and neither can see the send otherwise: the viewport,
    // which goes back to following the caret because typing is a request to be shown what you
    // typed, and the handover line, whose whole statement is about a composer the next keystroke
    // has already moved on from.
    var sends by mutableIntStateOf(0)
        private set

    private fun emit(text: String) {
        if (text.isEmpty()) return
        sends++
        trace?.sent()
        typed(text)
        io.send(ClientMsg.InputText(paneId, text, typed = true, paste = onePaste(text)))
    }

    // A chord no byte stream can carry: the pane's side encodes it for the program that sits in
    // there, the way a terminal would.
    fun keys(names: List<String>) {
        if (names.isEmpty()) return
        sends++
        trace?.sent()
        val first = names.firstOrNull().orEmpty()
        typed(if (first == "enter" || first == "shift+enter") "\r" else "")
        io.send(ClientMsg.InputKeys(paneId, names, typed = true))
    }

    // The submit is the hook, not the keystroke: by the time a whole command has been typed it is
    // already in the PTY, so the only thing that can still be held back is the Enter that runs it.
    fun raw(text: String) {
        if (text.isEmpty()) return
        if (guard == null) {
            emit(text)
            return
        }
        guard.clear()
        val pasted = pasteBody(text)
        if (pasted != null) {
            if (!guard.hold(pasted, text, paste = true)) emit(text)
            return
        }
        val submit = text.indexOfFirst { it == '\r' || it == '\n' }
        if (submit < 0) {
            emit(text)
            return
        }
        // **A payload is cut in two only when the guard actually keeps half of it back.** Every
        // `emit` is one `input` message, one `pane.send_text` and one write to the pty, and a
        // terminal program tells alt+enter (`ESC CR`) from Escape-then-Enter by nothing except
        // their arriving in one `read`: measured on a pty, two writes with no gap between them
        // always coalesce into one and two writes 1 ms apart never do. A second `pane.send_text`
        // is a socket round trip behind the first — #273 measures that round trip at p50 1.2 ms —
        // so cutting unconditionally broke the one chord that is two bytes, and left it working
        // only when the second write happened to beat the program to the scheduler.
        //
        // Asked before anything leaves, because what is ahead of the Enter has not been echoed
        // yet and so has to be appended to the line the guard reads either way.
        val typed = text.take(submit)
        if (!guard.hold(guard.commandLine() + typed, text.substring(submit), paste = false)) {
            emit(text)
            return
        }
        emit(typed)
    }

    fun confirmed(payload: String) {
        elsewhere()
        emit(payload)
    }

    // Probe #9: pane.send_text writes raw bytes with no bracketed-paste framing of its own. The
    // frame goes on here so a node too old to read `paste` still keeps a multi-line paste from
    // running line by line; a newer one takes it off again for a program that never asked for it.
    fun paste(text: String) {
        if (text.isEmpty()) return
        elsewhere()
        raw(PASTE_START + text + PASTE_END)
    }

    fun press(cap: KeyCap) {
        val ctrl = latches.ctrl.active()
        val alt = latches.alt.active()
        val shift = latches.shift.active()
        if (cap.send == Esc.ENTER && shift && !ctrl && !alt) {
            latches.consume()
            elsewhere()
            keys(listOf("shift+enter"))
            return
        }
        val payload = if (cap.csi) {
            Esc.modified(cap.send, ctrl, alt, shift)
        } else {
            decorate(cap.send, ctrl, alt, shift)
        }
        latches.consume()
        elsewhere()
        raw(payload)
    }

    // Characters arrive already composed by the platform; a latch only ever decorates the first
    // one, because the operator armed it for one keystroke. A payload that starts with a control
    // byte carries its own modifiers, except the two chords a latch can express: a shift-armed
    // Enter and a shift-armed Tab, which the latches do.
    fun type(text: String) {
        if (text.isEmpty()) return
        if (text[0].code < 0x20 || text[0] == '\u007f') {
            when {
                // A legacy terminal sends the same byte for the two, so the chord goes out as a
                // named key and the pane's side is the one that encodes it.
                text == Esc.ENTER && latches.shift.active() -> {
                    latches.consume()
                    keys(listOf("shift+enter"))
                }

                // Every physical keyboard sends a back-tab for shift+tab, and the pane reads
                // the difference.
                text == Esc.TAB && latches.shift.active() -> {
                    latches.consume()
                    raw(Esc.BACKTAB)
                }

                else -> {
                    // A control key is a keystroke, so the latch armed for it is spent here
                    // rather than leaking onto the next character.
                    latches.consume()
                    raw(text)
                }
            }
            return
        }
        if (!latches.ctrl.active() && !latches.alt.active() && !latches.shift.active()) {
            raw(text)
            return
        }
        val head = decorate(
            text.take(1),
            latches.ctrl.active(),
            latches.alt.active(),
            latches.shift.active(),
        )
        latches.consume()
        raw(head + text.drop(1))
    }

    private fun decorate(text: String, ctrl: Boolean, alt: Boolean, shift: Boolean): String {
        if (text.isEmpty()) return text
        var out = text
        if (shift && out == Esc.TAB) {
            // shift+tab is a back-tab on every physical keyboard, not a shifted tab.
            out = Esc.BACKTAB
        } else if (shift && out.length == 1) {
            out = shifted(out[0]).toString()
        }
        if (ctrl && out.length == 1) out = Esc.control(out[0]) ?: out
        if (alt) out = Esc.ESCAPE + out
        return out
    }

    private fun shifted(ch: Char): Char {
        if (ch.isLetter()) return ch.uppercaseChar()
        val index = SHIFTED_UNSHIFTED.indexOf(ch)
        return if (index >= 0) SHIFTED_SHIFTED[index] else ch
    }
}
