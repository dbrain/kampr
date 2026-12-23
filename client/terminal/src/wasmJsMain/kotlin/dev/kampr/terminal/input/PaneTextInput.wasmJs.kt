package dev.kampr.terminal.input

import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import dev.kampr.shared.platform.touchBrowser
import dev.kampr.shared.ui.keyPlatform
import dev.kampr.terminal.PaneSession
import kotlinx.coroutines.delay

// Android soft keyboards report keyCode 229 for every printable key, so keydown is unusable as
// the text path in a browser. The readable input is an offscreen contenteditable driven through
// beforeinput / input / composition*, diffed against what it last held. keydown is kept
// only for the keys a hardware keyboard sends and an IME never does.
private fun installDom(type: (String) -> Unit, chord: (String) -> String, reclaim: () -> Unit, keys: (String) -> Unit) {
    js(
        """
        (function () {
            if (globalThis.__kamprInput) {
                globalThis.__kamprInput.type = type;
                globalThis.__kamprInput.chord = chord;
                globalThis.__kamprInput.reclaim = reclaim;
                globalThis.__kamprInput.keys = keys;
                return;
            }
            var el = document.createElement('div');
            el.setAttribute('contenteditable', 'plaintext-only');
            el.setAttribute('autocapitalize', 'off');
            el.setAttribute('autocorrect', 'off');
            el.setAttribute('autocomplete', 'off');
            el.setAttribute('spellcheck', 'false');
            el.setAttribute('inputmode', 'text');
            el.setAttribute('enterkeyhint', 'enter');
            el.setAttribute('aria-label', 'terminal input');
            el.style.cssText = 'position:fixed;left:0;bottom:0;width:1px;height:1px;padding:0;' +
                'border:0;outline:none;opacity:0;color:transparent;caret-color:transparent;' +
                'background:transparent;overflow:hidden;z-index:-1;';
            document.body.appendChild(el);

            var state = { el: el, composed: null, hold: false, asked: false, type: type, chord: chord, reclaim: reclaim, keys: keys };
            state.typing = function () {
                var active = document.activeElement;
                while (active && active.shadowRoot && active.shadowRoot.activeElement) {
                    active = active.shadowRoot.activeElement;
                }
                return !!active && active !== el && (active.tagName === 'INPUT' ||
                    active.tagName === 'TEXTAREA' || active.isContentEditable);
            };
            document.addEventListener('focusout', function () { setTimeout(function () { state.reclaim(); }, 0); }, true);
            globalThis.__kamprInput = state;

            var handled = false;

            // `LateAlt`, for the keys the browser gives this handler rather than Compose.
            var altDown = -1, altUp = -1;
            function lateAlt(at) {
                return (altDown >= 0 && at - altDown <= 1000) || (altUp >= 0 && at - altUp <= 250);
            }

            function push(text) { if (text) state.type(text); }

            function diff(previous, current) {
                var shared = 0;
                while (shared < previous.length && shared < current.length &&
                       previous[shared] === current[shared]) shared++;
                var out = '';
                for (var i = shared; i < previous.length; i++) out += '\u007f';
                return out + current.slice(shared);
            }

            // Null is no composition of this pane's: one begun in another is not finished here.
            function compose(e) {
                if (state.composed === null) return;
                var data = e.data || '';
                push(diff(state.composed, data));
                state.composed = data;
            }

            el.addEventListener('compositionstart', function () { state.composed = ''; });
            el.addEventListener('compositionupdate', compose);
            el.addEventListener('compositionend', function (e) {
                compose(e);
                state.composed = null;
                el.textContent = '';
            });

            el.addEventListener('beforeinput', function (e) {
                if (e.isComposing) return;
                var kind = e.inputType;
                handled = true;
                if (kind === 'insertFromPaste') {
                    var pasted = e.data || (e.dataTransfer ? e.dataTransfer.getData('text') : '');
                    if (pasted) push('\u001b[200~' + pasted + '\u001b[201~');
                } else if (kind === 'insertText' || kind === 'insertReplacementText') {
                    push(e.data || '');
                } else if (kind === 'deleteContentBackward' || kind === 'deleteWordBackward') {
                    push('\u007f');
                } else if (kind === 'deleteContentForward') {
                    push('\u001b[3~');
                } else if (kind === 'insertLineBreak' || kind === 'insertParagraph') {
                    push('\r');
                } else {
                    handled = false;
                    return;
                }
                e.preventDefault();
            });

            el.addEventListener('input', function (e) {
                if (e.isComposing) return;
                var current = el.textContent || '';
                if (!handled && current.length) push(current);
                handled = false;
                if (current.length) el.textContent = '';
            });

            var named = {
                'Escape': '\u001b', 'Tab': '\t', 'Enter': '\r', 'Backspace': '\u007f',
                'Delete': '\u001b[3~', 'Insert': '\u001b[2~',
                'Home': '\u001b[H', 'End': '\u001b[F',
                'PageUp': '\u001b[5~', 'PageDown': '\u001b[6~',
                'ArrowUp': '\u001b[A', 'ArrowDown': '\u001b[B',
                'ArrowRight': '\u001b[C', 'ArrowLeft': '\u001b[D',
                'F1': '\u001bOP', 'F2': '\u001bOQ', 'F3': '\u001bOR', 'F4': '\u001bOS',
                'F5': '\u001b[15~', 'F6': '\u001b[17~', 'F7': '\u001b[18~', 'F8': '\u001b[19~',
                'F9': '\u001b[20~', 'F10': '\u001b[21~', 'F11': '\u001b[23~', 'F12': '\u001b[24~'
            };

            function modified(sequence, e) {
                if (!e.ctrlKey && !e.altKey && !e.shiftKey) return sequence;
                var code = 1;
                if (e.shiftKey) code += 1;
                if (e.altKey) code += 2;
                if (e.ctrlKey) code += 4;
                var last = sequence[sequence.length - 1];
                if (sequence.length === 3 && (sequence[1] === '[' || sequence[1] === 'O')) {
                    return '\u001b[1;' + code + last;
                }
                if (last === '~') return sequence.slice(0, -1) + ';' + code + '~';
                return sequence;
            }

            // A `^V` held back while the browser says whether a picture is on the clipboard. Its paste
            // comes inside the keydown's own turn (#728); a browser with nothing to paste may send
            // none, so the byte goes at the next key or the timer, whichever is first.
            function unasked() {
                if (!state.asked) return;
                state.asked = false;
                push('\u0016');
            }

            el.addEventListener('paste', function (e) {
                if (!state.asked) return;
                if (e.defaultPrevented) { state.asked = false; return; }
                e.preventDefault();
                unasked();
            });

            el.addEventListener('keyup', function (e) {
                if (e.key !== 'Alt' && e.key !== 'AltGraph') return;
                altUp = altDown < 0 ? -1 : e.timeStamp;
                altDown = -1;
            });

            el.addEventListener('keydown', function (e) {
                unasked();
                if (e.key === 'Alt' || e.key === 'AltGraph') {
                    altDown = e.timeStamp;
                    altUp = -1;
                    return;
                }
                if (e.isComposing || e.keyCode === 229) return;
                var sequence = named[e.key];
                var alt = e.altKey;
                if (e.key === 'Enter') {
                    alt = alt || lateAlt(e.timeStamp);
                    altUp = -1;
                } else if (e.key !== 'Shift' && e.key !== 'Control' && e.key !== 'Meta') {
                    altDown = altUp = -1;
                }
                if (sequence) {
                    if (sequence === '\t' && e.shiftKey) sequence = '\u001b[Z';
                    else if (sequence === '\r' && e.shiftKey) {
                        // A legacy terminal sends the same byte for Enter and shift+Enter, so
                        // the chord leaves as a named key beside the text: the pane's side is
                        // the one that encodes it for the program there.
                        if (state.keys) state.keys('shift+enter');
                        else push('\r');
                        e.preventDefault();
                        return;
                    }
                    else if (sequence.length > 1) sequence = modified(sequence, e);
                    else if (alt) sequence = '\u001b' + sequence;
                    push(sequence);
                    e.preventDefault();
                    return;
                }
                if ((e.ctrlKey || e.metaKey) && e.key && e.key.length === 1) {
                    // Asked of `paneChords.kt` rather than decided here: this handler owns the
                    // browser's half — which key, which modifiers, and whether the page keeps its
                    // default — and the meaning of a chord is one table in common code.
                    var verdict = state.chord(
                        e.key + (e.ctrlKey ? 'c' : '') + (e.metaKey ? 'm' : '') + (e.shiftKey ? 's' : '')
                    );
                    // Taken: the selection has been copied or the clipboard read, here in Kotlin.
                    // Passed: a chord carrying the platform's command key, which is the browser's
                    // — `⌘T`, `⌘W`, `⌘L` — and must reach it with its default intact.
                    if (verdict === 'taken') { e.preventDefault(); return; }
                    if (verdict === 'ask' && !e.altKey) {
                        state.asked = true;
                        setTimeout(unasked, 50);
                        return;
                    }
                    if (verdict === 'pass') { return; }
                    var lower = e.key.toLowerCase();
                    var body = null;
                    if (lower >= 'a' && lower <= 'z') {
                        body = String.fromCharCode(lower.charCodeAt(0) - 96);
                    } else if (lower === ' ' || lower === '@') { body = '\u0000'; }
                    else if (lower === '[') { body = '\u001b'; }
                    else if (lower === '\\') { body = '\u001c'; }
                    else if (lower === ']') { body = '\u001d'; }
                    else if (lower === '_' || lower === '-') { body = '\u001f'; }
                    if (body !== null) {
                        push(e.altKey ? '\u001b' + body : body);
                        e.preventDefault();
                    }
                }
            });

        })()
        """,
    )
}

// The chord's whole descriptor in one string, because it crosses into JS and back: the key
// itself, then `c`, `m` and `s` for the modifiers that were down. The answer is what the DOM
// handler does next — take the key, send a control byte, or leave it to the browser.
private fun answerChord(descriptor: String): String {
    val key = descriptor.firstOrNull() ?: return "pass"
    val flags = descriptor.drop(1)
    val ctrl = flags.contains('c')
    val meta = flags.contains('m')
    val shift = flags.contains('s')
    val chord = paneChord(key, ctrl = ctrl, meta = meta, shift = shift)
    // The browser's own paste is the only one that carries a file (`FilePick.wasmJs.kt`), and its
    // text comes back as `insertFromPaste`. ctrl+shift+V is a plain-text paste there (#728), so it
    // stays ours to read.
    if (chord == PaneChord.Paste && meta) return "pass"
    val pane = PaneKeyboard.holder
    if (chord != null && pane != null) {
        pane.chord(chord)
        return "taken"
    }
    // An agent reads `^V` as "take the picture off the clipboard" and looks on its own machine's.
    // Only here is the chord also the browser's paste; on a Mac that is ⌘V.
    if (key == 'v' && ctrl && !meta && !shift && pane?.takesPictures?.invoke() == true && !keyPlatform().mac) return "ask"
    // With nothing standing to act on it, the key is left to the browser rather than swallowed:
    // a copy that reaches nothing is a copy that did nothing, and preventing the default as well
    // would take away the only other thing that might have.
    if (chord != null) return "pass"
    return if (chordSendsControl(ctrl = ctrl, meta = meta)) "control" else "pass"
}

private fun typeAtPane(text: String) {
    PaneKeyboard.holder?.type?.invoke(text)
}

private fun sendKey(name: String) {
    PaneKeyboard.holder?.key?.invoke(name)
}

internal fun installInput() = installDom(::typeAtPane, ::answerChord, ::reclaimInputFocus, ::sendKey)

// `touchBrowser` and not the key row's reading, because these are two questions off one browser
// and they want different thresholds. Here the question is whether focusing would raise a soft
// keyboard over the pane, and only a coarse pointer has one to raise — so a browser that reports
// no input device at all is held, not left alone. The key row asks whether there is a hardware
// keyboard, which nothing has answered in that case, and it offers the row. Sharing one answer
// meant a browser reporting nothing had to be either a desk or a phone for both, and it is
// neither.
//
// What this one means: focusing is what raises the keys, so a touch browser is left alone until
// the operator asks — a pane that opened underneath the keyboard is the regression this guards.
// A desk browser has no keys to raise, so the input holds the focus for as long as a pane is on
// screen, which is the only thing that makes a hardware keyboard reach the pane at all.

internal fun holdsInput(enabled: Boolean, keyboardAsked: Boolean, touch: Boolean): Boolean = enabled && (keyboardAsked || !touch)

// Standing down has to hand the focus *somewhere*, not merely let go of it.
//
// Measured in a real Chromium against the real client: blurring alone drops the slot to `BODY`, and
// Compose reads keys off its own `<canvas>` — so with a sheet open nothing had them at all. Escape
// did not dismiss, and the sheet's own `+`/`-` did nothing. Focusing the canvas by hand at that
// point made both work immediately, which is what this does. The canvas already carries
// `tabindex="0"`; it lives inside the shadow root `ComposeViewport` builds, so it is found by
// walking those rather than by a plain `querySelector`.
//
// `yieldToText` is for a claim nobody gestured for — `enabled` coming back on — which must not
// take the slot from a text field that has it. The hold is still set, so the reclaim hands the
// keys to the pane when that field lets go.
internal fun focusInput(open: Boolean, yieldToText: Boolean = false) {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            if (!s) return;
            s.hold = open;
            if (open) {
                if (yieldToText && s.typing()) return;
                s.el.textContent = '';
                s.el.focus({ preventScroll: true });
                return;
            }
            if (s.typing()) return;
            s.el.blur();
            var find = function (root) {
                var c = root.querySelector ? root.querySelector('canvas') : null;
                if (c) return c;
                var kids = root.querySelectorAll ? root.querySelectorAll('*') : [];
                for (var i = 0; i < kids.length; i++) {
                    if (kids[i].shadowRoot) {
                        var f = find(kids[i].shadowRoot);
                        if (f) return f;
                    }
                }
                return null;
            };
            var canvas = find(document);
            if (canvas) canvas.focus({ preventScroll: true });
        })()
        """,
    )
}

// DOM focus is one slot for the whole page, and the pane's claim on it used to be asserted exactly
// once — from a `LaunchedEffect` keyed on the keyboard cap, a focus request, a settled gesture and
// `enabled`. None of those move when something else on the page takes the slot, so the claim was
// never renewed: the conversation composer, a button, any page chrome took the keyboard and kept
// it, and the pane went on painting frames from the desk while every keystroke went to the page.
// A pane that shows output and takes no keys, with nothing complaining, is the shape this exists
// to stop.
//
// Renewed on every `focusout` anywhere in the document, a turn later so the slot has landed. The
// strand is usually the *second* move: the composer takes the focus legitimately and hands it back
// to the body when it closes, and that blur is the one heard here. A focused element that is
// simply removed fires nothing at all (measured in Chrome), so a slow timer backs the event up.
// Never a frame: awaiting one is a `requestAnimationFrame` and a repaint of the whole scene, and a
// per-frame renewal held every desk tab with a pane open at the display's refresh rate.
//
// Standing down for a live text field is what keeps the composer usable: Compose's own text input
// is a real contenteditable in this DOM, inside the shadow root `ComposeViewport` builds, where
// `document.activeElement` names only the host — so the walk goes down through shadow roots to
// the element that really holds the focus. An editable element holding the focus is always someone
// who needs the keys more than the pane does. Everything else — a button, the body, nothing at
// all — is not typing, and the pane takes the slot back.
private const val RECLAIM_BACKSTOP_MS = 250L

internal fun reclaimInputFocus() {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            if (!s || !s.hold) return;
            if (document.activeElement === s.el || s.typing()) return;
            s.el.focus({ preventScroll: true });
        })()
        """,
    )
}

@Composable
actual fun PaneTextInput(
    session: PaneSession,
    sink: InputSink,
    enabled: Boolean,
    onChord: (PaneChord) -> Unit,
    modifier: Modifier,
    takesPictures: Boolean,
) {
    LaunchedEffect(Unit) { installInput() }
    val touch = remember { touchBrowser() }
    val latestChord by rememberUpdatedState(onChord)
    val pictures by rememberUpdatedState(takesPictures)
    val claim = remember(session, sink, touch) {
        PaneClaim(
            holds = { holdsInput(true, session.keyboardOpen, touch) },
            type = sink::type,
            key = { sink.keys(listOf(it)) },
            chord = { latestChord(it) },
            takesPictures = { pictures },
        )
    }
    DisposableEffect(claim, enabled) {
        if (enabled) PaneKeyboard.take(claim)
        onDispose { PaneKeyboard.release(claim) }
    }
    LaunchedEffect(claim, session.keyboardOpen, session.focusRequests, session.surfaceSettled) {
        if (enabled) PaneKeyboard.ask(claim) else PaneKeyboard.idle()
    }
    LaunchedEffect(claim, enabled) {
        if (enabled) PaneKeyboard.ask(claim, yieldToText = true) else PaneKeyboard.idle()
    }
    LaunchedEffect(enabled) {
        if (!enabled) return@LaunchedEffect
        while (true) {
            delay(RECLAIM_BACKSTOP_MS)
            reclaimInputFocus()
        }
    }
    Box(modifier)
}
