package dev.kampr.terminal.input

import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import dev.kampr.shared.platform.touchBrowser
import dev.kampr.terminal.PaneSession
import kotlinx.coroutines.delay

// Android soft keyboards report keyCode 229 for every printable key, so keydown is unusable as
// the text path in a browser. The readable input is an offscreen contenteditable driven through
// beforeinput / input / composition*, diffed against what it last held. keydown is kept
// only for the keys a hardware keyboard sends and an IME never does.
private fun installDom(notify: () -> Unit, chord: (String) -> String, reclaim: () -> Unit, keys: (String) -> Unit) {
    js(
        """
        (function () {
            if (globalThis.__kamprInput) {
                globalThis.__kamprInput.notify = notify;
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

            var state = { el: el, queue: [], hold: false, notify: notify, chord: chord, reclaim: reclaim, keys: keys };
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

            var composed = '';
            var handled = false;

            // `LateAlt`, for the keys the browser gives this handler rather than Compose.
            var altDown = -1, altUp = -1;
            function lateAlt(at) {
                return (altDown >= 0 && at - altDown <= 1000) || (altUp >= 0 && at - altUp <= 250);
            }

            function push(text) { if (text) state.queue.push(text); }

            function listen(type, handler) {
                el.addEventListener(type, function (e) {
                    handler(e);
                    if (state.queue.length && state.notify) state.notify();
                });
            }

            function diff(previous, current) {
                var shared = 0;
                while (shared < previous.length && shared < current.length &&
                       previous[shared] === current[shared]) shared++;
                var out = '';
                for (var i = shared; i < previous.length; i++) out += '\u007f';
                return out + current.slice(shared);
            }

            listen('compositionstart', function () { composed = ''; });
            listen('compositionupdate', function (e) {
                var data = e.data || '';
                push(diff(composed, data));
                composed = data;
            });
            listen('compositionend', function (e) {
                var data = e.data || '';
                push(diff(composed, data));
                composed = '';
                el.textContent = '';
            });

            listen('beforeinput', function (e) {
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

            listen('input', function (e) {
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

            listen('keyup', function (e) {
                if (e.key !== 'Alt' && e.key !== 'AltGraph') return;
                altUp = altDown < 0 ? -1 : e.timeStamp;
                altDown = -1;
            });

            listen('keydown', function (e) {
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
                        // the chord leaves as a named key beside the queue: the pane's side is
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
                    if (verdict !== 'control') { return; }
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

internal fun drainInput(): String = js("(function () { var s = globalThis.__kamprInput; if (!s || !s.queue.length) return ''; var out = s.queue.join(''); s.queue.length = 0; return out; })()")

// The queue used to be emptied from a Compose frame loop, and `withFrameNanos` is
// `requestAnimationFrame`. A browser stops calling that back for a hidden tab, so the drain parked
// with the tab and whatever was in the array arrived in one lump when the tab came back, with
// nothing saying so; and even on a visible tab every keystroke waited up to a frame before it was
// sent, which is the only latency Kampr still owns: #273 puts herdr's own share at 1-3 ms.
//
// So a listener hands over before it returns and delivery has no clock at all. The array stays,
// because the ordering is the array: several events land in one turn of the event loop,
// `compositionupdate` interleaves with `beforeinput`, and the order they arrived in is what the
// operator typed. Only the emptying moved.
//
// A keystroke that lands with no sink standing stays queued and goes to the next one the instant
// it stands up, which is what makes the handover between two panes lossless. Nothing waits here
// for a frame any more, so a keystroke that does not reach the pane is one the socket could not
// carry — and that one is counted by `PaneState.undelivered` and badged, where an operator can
// see it. This array was upstream of every counter in the client.
private var deliverTo: ((String) -> Unit)? = null

// The copy and paste chords do not go to the pane, so they do not go through the queue either:
// they are actions on the surface that put them up, and the surface is what holds the selection
// and the clipboard.
private var chordTo: ((PaneChord) -> Unit)? = null

internal fun deliverChordsTo(take: ((PaneChord) -> Unit)?) {
    chordTo = take
}

// A named key, the way a chord is delivered: it is not text, so it does not go through the
// queue, and the pane's side is the one that encodes it for the program there.
private var keysTo: ((String) -> Unit)? = null

internal fun deliverKeysTo(take: ((String) -> Unit)?) {
    keysTo = take
}

internal fun sendKey(name: String) {
    keysTo?.invoke(name)
}

private fun flushInput() {
    val deliver = deliverTo ?: return
    val pending = drainInput()
    if (pending.isNotEmpty()) deliver(pending)
}

internal fun deliverInputTo(deliver: ((String) -> Unit)?) {
    flushInput()
    deliverTo = deliver
    flushInput()
}

// The chord's whole descriptor in one string, because it crosses into JS and back: the key
// itself, then `c`, `m` and `s` for the modifiers that were down. The answer is what the DOM
// handler does next — take the key, send a control byte, or leave it to the browser.
private fun answerChord(descriptor: String): String {
    val key = descriptor.firstOrNull() ?: return "pass"
    val flags = descriptor.drop(1)
    val chord = paneChord(key, ctrl = flags.contains('c'), meta = flags.contains('m'), shift = flags.contains('s'))
    val take = chordTo
    if (chord != null && take != null) {
        take(chord)
        return "taken"
    }
    // With nothing standing to act on it, the key is left to the browser rather than swallowed:
    // a copy that reaches nothing is a copy that did nothing, and preventing the default as well
    // would take away the only other thing that might have.
    if (chord != null) return "pass"
    return if (chordSendsControl(ctrl = flags.contains('c'), meta = flags.contains('m'))) "control" else "pass"
}

internal fun installInput() = installDom(::flushInput, ::answerChord, ::reclaimInputFocus, ::sendKey)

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
// is a real `<textarea>` in this DOM, inside the shadow root `ComposeViewport` builds, where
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
) {
    LaunchedEffect(Unit) { installInput() }
    val touch = remember { touchBrowser() }
    LaunchedEffect(session.keyboardOpen, session.focusRequests, session.surfaceSettled) {
        focusInput(holdsInput(enabled, session.keyboardOpen, touch))
    }
    LaunchedEffect(enabled) {
        focusInput(holdsInput(enabled, session.keyboardOpen, touch), yieldToText = true)
    }
    DisposableEffect(sink, enabled) {
        deliverInputTo(if (enabled) sink::type else null)
        deliverKeysTo(if (enabled) { name -> sink.keys(listOf(name)) } else null)
        onDispose {
            deliverInputTo(null)
            deliverKeysTo(null)
        }
    }
    // Ungated, because this is a route and not a permission: whether any key reaches the handler
    // at all is `holdsInput`'s answer, and a read-only pane never takes the focus. What a paste
    // chord does on a device that may not type is the caller's to refuse, the way the selection
    // pill refuses it — by handing in nothing to call.
    DisposableEffect(onChord) {
        deliverChordsTo(onChord)
        onDispose { deliverChordsTo(null) }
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
