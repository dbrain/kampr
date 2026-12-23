package dev.kampr.terminal

import dev.kampr.terminal.input.PaneChord
import dev.kampr.terminal.input.PaneClaim
import dev.kampr.terminal.input.PaneKeyboard
import dev.kampr.terminal.input.installInput
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

internal fun inputFocused(): Boolean = js("(function(){ var s = globalThis.__kamprInput; return !!(s && document.activeElement === s.el); })()")

// Karma's own browser is a headless Chromium reporting no input device at all, so a desk and a
// phone both have to be handed to the code as the readings they give. `dev.kampr.shared` measures
// the reading itself; what is faked here is only enough of it to pick a side.
internal fun pretendPointer(hover: String, pointer: String) {
    js(
        """
        (function () {
            if (!globalThis.__kamprRealMatchMedia) globalThis.__kamprRealMatchMedia = window.matchMedia;
            Object.defineProperty(window, 'matchMedia', {
                value: function (q) {
                    var ok = true;
                    var re = /\((hover|pointer)\s*:\s*([a-z]+)\)/g;
                    var m;
                    while ((m = re.exec(q)) !== null) {
                        if ((m[1] === 'hover' ? hover : pointer) !== m[2]) ok = false;
                    }
                    return { matches: ok, media: q };
                },
                configurable: true,
            });
        })()
        """,
    )
}

internal fun stopPretending() {
    js(
        """
        (function () {
            if (globalThis.__kamprRealMatchMedia) {
                Object.defineProperty(window, 'matchMedia', {
                    value: globalThis.__kamprRealMatchMedia, configurable: true,
                });
            }
        })()
        """,
    )
}

internal fun pretendDesk() = pretendPointer(hover = "hover", pointer = "fine")

internal fun pretendPhone() = pretendPointer(hover = "none", pointer = "coarse")

// A hardware chord as the browser reports one, and whether the page got to keep its default. A
// keydown the handler did not `preventDefault` is a keydown the browser is still free to act on,
// which for `⌘T` is the whole point.
internal fun chordKey(key: String, ctrl: Boolean, meta: Boolean, shift: Boolean, repeat: Boolean = false): Boolean = js(
    """
        (function () {
            var s = globalThis.__kamprInput;
            var e = new KeyboardEvent('keydown', {
                key: key, ctrlKey: ctrl, metaKey: meta, shiftKey: shift, repeat: repeat,
                bubbles: true, cancelable: true,
            });
            s.el.dispatchEvent(e);
            return !e.defaultPrevented;
        })()
        """,
)

internal fun composingChord(key: String) {
    js(
        """
        (function () {
            globalThis.__kamprInput.el.dispatchEvent(new KeyboardEvent('keydown', {
                key: key, ctrlKey: true, isComposing: true, bubbles: true, cancelable: true,
            }));
        })()
        """,
    )
}

internal fun putStage(): org.w3c.dom.Element = js(
    "(function () { var d = document.createElement('div'); d.id = 'pane-stage'; document.body.appendChild(d); return d; })()",
)

internal fun removeStage() {
    js("(function () { var d = document.getElementById('pane-stage'); if (d) d.remove(); })()")
}

internal suspend fun pause(ms: Long) = withContext(Dispatchers.Default) { delay(ms) }

internal fun typeIntoWhateverHasTheFocus(text: String) {
    js(
        """
        (function () {
            var a = document.activeElement;
            while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
            if (!a) return;
            if (a.tagName === 'TEXTAREA' || a.tagName === 'INPUT') {
                a.dispatchEvent(new InputEvent('beforeinput', { data: text, inputType: 'insertText', bubbles: true, cancelable: true }));
                a.value = a.value + text;
                a.dispatchEvent(new InputEvent('input', { data: text, inputType: 'insertText', bubbles: true }));
            } else {
                a.dispatchEvent(new InputEvent('beforeinput', { data: text, inputType: 'insertText', bubbles: true, cancelable: true }));
            }
        })()
        """,
    )
}

// A pane standing to take what the page's input hears.
internal class StandingPane(takesPictures: Boolean = false) {
    val delivered = mutableListOf<String>()
    val named = mutableListOf<String>()
    val chords = mutableListOf<PaneChord>()
    private val claim = PaneClaim({ true }, { delivered += it }, { named += it }, { chords += it }, { takesPictures })

    init {
        installInput()
        PaneKeyboard.ask(claim)
    }

    fun typed(): String = delivered.joinToString("").also { delivered.clear() }

    fun leave() = PaneKeyboard.release(claim)
}
