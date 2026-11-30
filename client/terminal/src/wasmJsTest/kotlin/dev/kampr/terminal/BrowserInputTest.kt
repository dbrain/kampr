package dev.kampr.terminal

import dev.kampr.shared.platform.touchBrowser
import dev.kampr.terminal.input.PaneChord
import dev.kampr.terminal.input.deliverChordsTo
import dev.kampr.terminal.input.deliverInputTo
import dev.kampr.terminal.input.deliverKeysTo
import dev.kampr.terminal.input.drainInput
import dev.kampr.terminal.input.focusInput
import dev.kampr.terminal.input.holdsInput
import dev.kampr.terminal.input.installInput
import dev.kampr.terminal.input.reclaimInputFocus
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private fun stealFocus() {
    js("(function () { var s = globalThis.__kamprInput; if (s) s.el.blur(); })()")
}

private fun typeKey(key: String) {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            s.el.dispatchEvent(new KeyboardEvent('keydown', { key: key, bubbles: true, cancelable: true }));
        })()
        """,
    )
}

// A hardware chord with alt held, as a real Chrome delivers one. Measured through CDP against
// the handler itself: Chrome carries `altKey` on the *first* keydown after a focus change exactly
// as it does on the tenth, on a fresh page, and after a lone Alt press — so the modifier is never
// the thing that goes missing here.
private fun altKey(key: String) {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            s.el.dispatchEvent(new KeyboardEvent('keydown', {
                key: key, altKey: true, bubbles: true, cancelable: true,
            }));
        })()
        """,
    )
}

private fun bareKey(type: String, key: String) {
    js(
        """
        (function () {
            globalThis.__kamprInput.el.dispatchEvent(new KeyboardEvent(type, { key: key, bubbles: true, cancelable: true }));
        })()
        """,
    )
}

private fun shiftKey(key: String) {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            s.el.dispatchEvent(new KeyboardEvent('keydown', {
                key: key, shiftKey: true, bubbles: true, cancelable: true,
            }));
        })()
        """,
    )
}

// What a printable key produces on this path: an IME and a soft keyboard both report keyCode 229
// to keydown, so `beforeinput` is the one that carries the character.
private fun typeText(data: String) {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            s.el.dispatchEvent(new InputEvent('beforeinput', {
                inputType: 'insertText', data: data, bubbles: true, cancelable: true,
            }));
        })()
        """,
    )
}

private fun composeKey(type: String, data: String) {
    js(
        """
        (function () {
            var s = globalThis.__kamprInput;
            s.el.dispatchEvent(new CompositionEvent(type, { data: data, bubbles: true }));
        })()
        """,
    )
}

// A hidden tab, as far as anything in the client can tell one: the document says hidden, and
// `requestAnimationFrame` takes the callback and never calls it. ChromeHeadless cannot be hidden
// for real — measured on Chrome 151: opening a popup leaves this page `visible` and still ticking
// (32 frames in 500 ms), and a `display:none` iframe gets its frames too — so the two things the
// browser does to a hidden tab are done to it here instead.
private fun parkTheTab() {
    js(
        """
        (function () {
            if (globalThis.__kamprRealRaf) return;
            globalThis.__kamprRealRaf = window.requestAnimationFrame;
            globalThis.__kamprFramesAsked = 0;
            window.requestAnimationFrame = function () { globalThis.__kamprFramesAsked++; return 0; };
            Object.defineProperty(document, 'hidden', { value: true, configurable: true });
            Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });
            document.dispatchEvent(new Event('visibilitychange'));
        })()
        """,
    )
}

private fun showTheTab() {
    js(
        """
        (function () {
            if (!globalThis.__kamprRealRaf) return;
            window.requestAnimationFrame = globalThis.__kamprRealRaf;
            globalThis.__kamprRealRaf = null;
            delete document.hidden;
            delete document.visibilityState;
            document.dispatchEvent(new Event('visibilitychange'));
        })()
        """,
    )
}

private fun framesAskedFor(): Int = js("globalThis.__kamprFramesAsked || 0")

private const val TURN_MS = 20L

// A rival for the one focus slot the page has. A `textarea` is the shape Compose's own text input
// takes in this DOM, so it is what the conversation composer looks like from here; a `button` is
// every other focusable thing on the page.
private fun putRival(tag: String) {
    js(
        """
        (function () {
            var old = globalThis.__kamprRival;
            if (old && old.parentNode) old.parentNode.removeChild(old);
            var el = document.createElement(tag);
            if (tag === 'button') el.textContent = 'x';
            document.body.appendChild(el);
            globalThis.__kamprRival = el;
            el.focus();
        })()
        """,
    )
}

private fun putShadowRival() {
    js(
        """
        (function () {
            var old = globalThis.__kamprRival;
            if (old && old.parentNode) old.parentNode.removeChild(old);
            var host = document.createElement('div');
            var field = document.createElement('textarea');
            host.attachShadow({ mode: 'open' }).appendChild(field);
            document.body.appendChild(host);
            globalThis.__kamprRival = host;
            field.focus();
        })()
        """,
    )
}

private fun shadowRivalFocused(): Boolean = js(
    "(function () { var h = globalThis.__kamprRival; return !!h && h.shadowRoot.activeElement !== null; })()",
)

private fun dismissRival() {
    js(
        """
        (function () {
            var el = globalThis.__kamprRival;
            if (!el) return;
            el.blur();
            if (el.parentNode) el.parentNode.removeChild(el);
            globalThis.__kamprRival = null;
        })()
        """,
    )
}

// Runs in a real ChromeHeadless, which is the only place the browser half of the input exists.
// Everything here is the DOM the wasm build actually talks to, not a model of it.
class BrowserInputTest {
    @Test
    fun theOffscreenInputCanBeGivenAndTakenTheKeyboardFocus() {
        installInput()
        focusInput(false)
        assertFalse(inputFocused(), "blurring left the offscreen input holding the keyboard")
        focusInput(true)
        assertTrue(inputFocused(), "the offscreen input refused the focus the pane gave it")
        focusInput(false)
    }

    // The report: a browser terminal that shows frames and takes no keys. The desktop layout
    // carries no key row, so `keyboardOpen` is never set, so the input was never focused and
    // every keystroke went to the page instead of the pane.
    @Test
    fun aDeskBrowserHoldsTheInputWithNobodyHavingAskedForAKeyboard() {
        try {
            pretendDesk()
            assertFalse(touchBrowser(), "this browser reported a touchscreen it does not have")
            assertTrue(
                holdsInput(enabled = true, keyboardAsked = false, touch = touchBrowser()),
                "a pane on a desk browser has to hold the input before anything is asked for",
            )
        } finally {
            stopPretending()
        }
    }

    // The half of the split that lives here. The key row and the focus ask two different questions
    // of one browser, and a browser reporting no input device answers neither — so they are allowed
    // to disagree, and they do. The key row offers itself, because nothing said there is a
    // keyboard. The focus is held, because there is no soft keyboard to raise over the pane and a
    // pane that refuses the focus takes no keys at all. Sharing one answer is what made this a
    // choice between a desk and a phone for a machine that is neither.
    @Test
    fun aBrowserThatReportsNoInputDeviceAtAllStillHoldsTheInput() {
        stopPretending()
        assertFalse(touchBrowser(), "the headless harness reported a touchscreen it does not have")
        assertTrue(
            holdsInput(enabled = true, keyboardAsked = false, touch = touchBrowser()),
            "a browser with no keyboard to raise over the pane still refused the focus",
        )
    }

    // The guard: focusing is what raises the keys, so a touch browser must be left alone until
    // the operator asks. A coarse primary pointer is the reading a phone gets right, and this is
    // it, faked.
    @Test
    fun aTouchBrowserIsLeftAloneUntilTheOperatorAsksForAKeyboard() {
        try {
            pretendPhone()
            assertTrue(touchBrowser(), "a touchscreen reading was not believed")
            assertFalse(
                holdsInput(enabled = true, keyboardAsked = false, touch = touchBrowser()),
                "a pane opening on a phone browser raised the keyboard over itself",
            )
            assertTrue(
                holdsInput(enabled = true, keyboardAsked = true, touch = touchBrowser()),
                "the keyboard cap stopped working on a phone browser",
            )
        } finally {
            stopPretending()
        }
    }

    // Which is also what keeps the mosaic honest: every cell but the focused one is handed a
    // read-only `PaneIo`, so a screen full of terminals has exactly one that can take the keys.
    @Test
    fun aReadOnlyPaneNeverHoldsTheInput() {
        assertFalse(holdsInput(enabled = false, keyboardAsked = true, touch = false))
        assertFalse(holdsInput(enabled = false, keyboardAsked = false, touch = false))
    }

    // A pointer down on the canvas blurs the offscreen input, and a desk browser has no keyboard
    // request to notice — so a scroll on the grid left the pane deaf. `reclaimKeyboard` is the
    // cue, and it has to fire whether or not a keyboard was ever asked for.
    @Test
    fun aGestureThatBlurredTheInputEndsWithTheFocusBack() {
        installInput()
        focusInput(true)
        stealFocus()
        assertFalse(inputFocused(), "the harness never took the focus away")

        val session = PaneSession("01JKAMPRNODE0000000000000/w1:p1")
        val before = session.surfaceSettled
        session.reclaimKeyboard()
        assertTrue(session.surfaceSettled > before, "a settled gesture told nobody about itself")

        focusInput(holdsInput(true, session.keyboardOpen, touchBrowser()))
        assertTrue(inputFocused(), "the pane never took back the focus the gesture cost it")
        focusInput(false)
    }

    // The report: a browser pane kept painting frames from the desk and stopped taking keys, for
    // good. DOM focus is one slot for the whole page and the pane asserted its claim on it exactly
    // once, from a `LaunchedEffect` keyed on four things a composer never moves — so whatever took
    // the slot next kept it, and the pane went deaf with nothing complaining. The operator had
    // just used the conversation composer, which is exactly this.
    @Test
    fun aComposerThatTookTheKeyboardHandsItBackWhenItIsDoneWithIt() {
        installInput()
        focusInput(true)
        assertTrue(inputFocused(), "the pane never held the keyboard to begin with")

        putRival("textarea")
        assertFalse(inputFocused(), "the harness never moved the focus off the pane")
        reclaimInputFocus()
        assertFalse(inputFocused(), "the pane stole the keyboard back from a live text field")

        dismissRival()
        reclaimInputFocus()
        assertTrue(inputFocused(), "the pane never took the keyboard back after the composer closed")
        focusInput(false)
    }

    // The same composer with nobody renewing the claim by hand: the blur it hands the focus back
    // with is the cue, so the pane is holding the keys again a turn later and no frame was spent.
    @Test
    fun aComposerThatClosesHandsTheKeyboardBackWithNobodyAsking() = runTest {
        installInput()
        focusInput(true)
        putRival("textarea")
        withContext(Dispatchers.Default) { delay(TURN_MS) }
        assertFalse(inputFocused(), "the pane stole the keyboard back from a live text field")

        dismissRival()
        withContext(Dispatchers.Default) { delay(TURN_MS) }
        assertTrue(inputFocused(), "the pane never heard the composer hand the keyboard back")
        focusInput(false)
    }

    // Compose's text input is a `textarea` inside the shadow root `ComposeViewport` builds, and
    // `document.activeElement` stops at the shadow host: a reclaim that trusted it saw a `DIV`,
    // called the composer "not typing" and took the keyboard, so the operator's words reached the
    // terminal. Measured against a rival that does not fight back, as Compose's does.
    @Test
    fun aTextFieldInsideAShadowRootKeepsTheKeyboardThroughAReclaim() {
        installInput()
        focusInput(true)
        putShadowRival()
        assertTrue(shadowRivalFocused(), "the shadow rival never took the focus, so this proves nothing")

        reclaimInputFocus()

        assertTrue(shadowRivalFocused(), "the pane stole the keyboard from a text field in a shadow root")
        assertFalse(inputFocused())
        dismissRival()
        focusInput(false)
    }

    // `enabled` flips back on when a sheet, a prompt or a cover closes, and the pane claims the
    // keyboard for it. That flip has nothing to do with where the operator is typing, so it must
    // not take the slot from a text field that has it; a gesture on the grid still does.
    @Test
    fun aPaneComingBackOnYieldsToATextFieldButAGestureDoesNot() {
        installInput()
        focusInput(true)
        putShadowRival()
        assertTrue(shadowRivalFocused(), "the shadow rival never took the focus, so this proves nothing")

        focusInput(true, yieldToText = true)

        assertTrue(shadowRivalFocused(), "the pane took the keyboard from a text field when it came back on")
        assertFalse(inputFocused())

        focusInput(true)

        assertTrue(inputFocused(), "a gesture on the grid no longer takes the keyboard")
        dismissRival()
        focusInput(false)
    }

    // Not every rival for the focus gives it up again. A button keeps it until something else asks,
    // and nothing was asking — so a single tap on the pane chrome cost the pane its keyboard with
    // no way back that did not involve touching the grid.
    @Test
    fun aButtonThatTookTheFocusDoesNotCostThePaneItsKeyboard() {
        installInput()
        focusInput(true)
        putRival("button")
        assertFalse(inputFocused(), "the harness never moved the focus off the pane")
        reclaimInputFocus()
        assertTrue(inputFocused(), "a press on the pane chrome left the pane deaf")
        dismissRival()
        focusInput(false)
    }

    // The guard on the renewal: it renews a claim, it never makes one. A phone browser is left
    // alone until the operator asks for a keyboard, and a renewal that ignored that
    // would raise the soft keyboard over every pane the moment it opened.
    @Test
    fun aReclaimRenewsAClaimAndNeverMakesOne() {
        installInput()
        focusInput(false)
        reclaimInputFocus()
        assertFalse(inputFocused(), "a reclaim raised a keyboard nobody had asked for")
    }

    @Test
    fun aKeyPressedOnTheFocusedInputArrivesAsItsEscapeSequence() {
        installInput()
        focusInput(true)
        drainInput()
        typeKey("Enter")
        assertEquals("\r", drainInput(), "a hardware Enter never reached the pane")
        typeKey("ArrowUp")
        assertEquals("\u001b[A", drainInput(), "a hardware arrow never reached the pane")
        focusInput(false)
    }

    // Every physical keyboard sends a back-tab for shift+tab; the handler used to send a plain
    // tab, so the pane read the two as one.
    @Test
    fun aShiftTabFromHardwareIsABacktab() {
        installInput()
        focusInput(true)
        drainInput()
        shiftKey("Tab")
        assertEquals("\u001b[Z", drainInput(), "shift+tab reached the pane as a plain tab")
        focusInput(false)
    }

    // A legacy terminal sends the same byte for Enter and shift+Enter, so the pane cannot tell
    // them apart out of the text stream: the chord is a named key, delivered beside the queue.
    @Test
    fun aShiftEnterFromHardwareIsANamedKey() {
        installInput()
        focusInput(true)
        drainInput()
        val named = mutableListOf<String>()
        deliverKeysTo { named += it }
        try {
            shiftKey("Enter")
            assertEquals(listOf("shift+enter"), named, "the chord never left as a key")
            assertEquals("", drainInput(), "the chord also leaked into the text stream")
        } finally {
            deliverKeysTo(null)
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The report: alt+enter in a Claude prompt box sometimes opens a line and sometimes sends the
    // message. `ESC CR` is one keystroke to a terminal program only while the two bytes arrive in
    // one `read`, so what this half owes the rest of the path is one hand-over carrying both —
    // never an `ESC` delivered on its own with the `CR` behind it.
    @Test
    fun altEnterLeavesTheBrowserAsOneKeystrokeRatherThanAnEscapeAndAnEnter() {
        installInput()
        focusInput(true)
        drainInput()
        val delivered = mutableListOf<String>()
        deliverInputTo { delivered += it }
        try {
            altKey("Enter")
            assertEquals(
                listOf("\u001b\r"),
                delivered,
                "alt+enter left the browser as something other than one Escape-Return keystroke",
            )
        } finally {
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The report of 2026-11-30: over a keyboard shared between two machines, alt+enter in a Claude
    // prompt box sent the message. The alt was let go of before the return went down.
    @Test
    fun anAltLetGoJustBeforeTheReturnStillRidesIt() = runTest {
        installInput()
        focusInput(true)
        drainInput()
        val delivered = mutableListOf<String>()
        deliverInputTo { delivered += it }
        try {
            val cases = listOf<Triple<String, String, suspend () -> Unit>>(
                Triple("let go just before", "\u001b\r") {
                    bareKey("keydown", "Alt")
                    bareKey("keyup", "Alt")
                },
                Triple("the return after that one", "\r") {},
                Triple("held, and not said to be", "\u001b\r") { bareKey("keydown", "AltGraph") },
                Triple("let go a while before", "\r") {
                    bareKey("keydown", "Alt")
                    bareKey("keyup", "Alt")
                    withContext(Dispatchers.Default) { delay(400) }
                },
                Triple("typed under", "\r") {
                    bareKey("keydown", "Alt")
                    bareKey("keydown", "q")
                    bareKey("keyup", "Alt")
                },
            )
            for ((what, sent, before) in cases) {
                before()
                delivered.clear()
                bareKey("keydown", "Enter")
                assertEquals(listOf(sent), delivered, what)
                bareKey("keyup", "AltGraph")
                if (sent != "\r") continue
                withContext(Dispatchers.Default) { delay(300) }
            }
        } finally {
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The report: every keystroke waited up to a frame — 16.7 ms at 60 Hz — before it was even
    // put on the wire, because the queue was emptied from a `withFrameNanos` loop and that is
    // `requestAnimationFrame`. #273 puts herdr's own share of the round trip at 1-3 ms and the
    // rest in the program the pane runs, which leaves this the only share Kampr had to give back.
    // So the frames are taken away outright here: delivery that needs one does not deliver.
    @Test
    fun aKeystrokeReachesThePaneWithNoAnimationFrameHavingRun() {
        installInput()
        focusInput(true)
        drainInput()
        val typed = StringBuilder()
        deliverInputTo { typed.append(it) }
        try {
            parkTheTab()
            typeKey("Enter")
            assertEquals("\r", typed.toString(), "a keystroke was still waiting for a frame")
            typeText("x")
            assertEquals("\rx", typed.toString(), "a typed character was still waiting for a frame")
            assertEquals(0, framesAskedFor(), "delivering a keystroke asked for an animation frame")
        } finally {
            showTheTab()
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The report: a tab left in the background swallows what is typed at it and hands the lot over
    // at once when it is looked at again, with nothing saying so. A browser stops calling
    // `requestAnimationFrame` back for a hidden tab, and the drain was riding it — so the queue
    // parked exactly as long as the tab was away. Delivery now happens inside the DOM event, which
    // a hidden tab does not throttle, and there is no clock left to park.
    @Test
    fun aTabThatIsHiddenDeliversWhatIsTypedAtItInsteadOfHoardingItUntilItIsShown() {
        installInput()
        focusInput(true)
        drainInput()
        val typed = StringBuilder()
        deliverInputTo { typed.append(it) }
        try {
            parkTheTab()
            typeText("l")
            typeText("s")
            typeKey("Enter")
            assertEquals("ls\r", typed.toString(), "a hidden tab hoarded what was typed at it")
            showTheTab()
            assertEquals("ls\r", typed.toString(), "the tab coming back delivered something twice")
        } finally {
            showTheTab()
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // Ordering is the only reason the queue is still there. An IME's `compositionupdate` fires
    // between the `beforeinput` of the keys typed around it, and the diff against what was
    // composed last is only correct read in the order it arrived — so delivering per event rather
    // than per frame has to produce the same bytes, in the same order, once each.
    @Test
    fun anImeCommitBetweenTwoTypedKeysArrivesInTheOrderItWasTyped() {
        installInput()
        focusInput(true)
        drainInput()
        val typed = StringBuilder()
        deliverInputTo { typed.append(it) }
        try {
            typeText("a")
            composeKey("compositionstart", "")
            composeKey("compositionupdate", "k")
            composeKey("compositionupdate", "ka")
            composeKey("compositionupdate", "\u304b")
            composeKey("compositionend", "\u304b")
            typeText("b")
            typeKey("Enter")
            assertEquals(
                "aka\u007f\u007f\u304bb\r",
                typed.toString(),
                "the pane was sent something other than what was typed, in some other order",
            )
        } finally {
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The seam the frame loop used to cover: it came round again whoever was listening, so a
    // keystroke that landed between two panes was picked up by the next turn. Nothing comes round
    // any more, so the handover itself has to carry what is waiting.
    @Test
    fun aKeystrokeThatLandedWithNoPaneToTakeItGoesToTheNextPaneRatherThanNowhere() {
        installInput()
        focusInput(true)
        drainInput()
        deliverInputTo(null)
        typeKey("ArrowUp")
        val typed = StringBuilder()
        try {
            deliverInputTo { typed.append(it) }
            assertEquals("\u001b[A", typed.toString(), "a keystroke typed between two panes was stranded")
        } finally {
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The report: the copy chord was sent to the pane as a control code, so **copying interrupted
    // the process**. `ctrl+shift+C` arrives here as `e.key === "C"`, and the handler lowercased it
    // and looked it straight up in the control table. `⌘C` hit the same branch, which made
    // Command-C a SIGINT on macOS.
    //
    // This is the browser half, in a real browser: what the DOM handler queues, and what it lets
    // the page keep. The meaning of each chord is `paneChord`'s, tested against its own table.
    @Test
    fun theCopyAndPasteChordsAreTakenOffTheKeyPathInsteadOfBeingSentToThePane() {
        installInput()
        focusInput(true)
        drainInput()
        val chords = mutableListOf<PaneChord>()
        val typed = StringBuilder()
        deliverChordsTo { chords += it }
        deliverInputTo { typed.append(it) }
        try {
            for (chord in listOf("c" to PaneChord.Copy, "v" to PaneChord.Paste)) {
                chords.clear()
                typed.clear()
                assertFalse(
                    chordKey(chord.first.uppercase(), ctrl = true, meta = false, shift = true),
                    "ctrl+shift+${chord.first} left the page its default",
                )
                assertEquals(listOf(chord.second), chords, "ctrl+shift+${chord.first} reached nothing")
                assertEquals("", typed.toString(), "ctrl+shift+${chord.first} was sent to the pane as bytes")

                chords.clear()
                assertFalse(
                    chordKey(chord.first, ctrl = false, meta = true, shift = false),
                    "the command chord left the page its default",
                )
                assertEquals(listOf(chord.second), chords, "the command chord reached nothing")
                assertEquals("", typed.toString(), "the command chord was sent to the pane as bytes")
            }
        } finally {
            deliverChordsTo(null)
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // ctrl+K opens the palette, and the input it would have reached is a DOM element Compose never
    // sees — so the browser half has to hand it back rather than queue `^K`, and ctrl+shift+K is
    // where `^K` went.
    @Test
    fun ctrlKIsHandedBackForThePaletteAndCtrlShiftKIsStillKillLine() {
        installInput()
        focusInput(true)
        drainInput()
        val chords = mutableListOf<PaneChord>()
        val typed = StringBuilder()
        deliverChordsTo { chords += it }
        deliverInputTo { typed.append(it) }
        try {
            assertFalse(chordKey("k", ctrl = true, meta = false, shift = false), "ctrl+K left the browser its default")
            assertEquals(listOf(PaneChord.Palette), chords, "ctrl+K reached nothing")
            assertEquals("", typed.toString(), "ctrl+K was sent to the pane as bytes")
            chords.clear()
            chordKey("K", ctrl = true, meta = false, shift = true)
            assertEquals("\u000b", typed.toString(), "ctrl+shift+K stopped sending ^K")
            assertTrue(chords.isEmpty(), "ctrl+shift+K was taken for the palette")
        } finally {
            deliverChordsTo(null)
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // And what must not change with it: an unshifted ctrl chord is still the control byte, which is
    // the whole of a terminal, and a shifted one that is not C or V still is too.
    @Test
    fun aPlainControlChordStillReachesThePaneAsItsByte() {
        installInput()
        focusInput(true)
        drainInput()
        val chords = mutableListOf<PaneChord>()
        val typed = StringBuilder()
        deliverChordsTo { chords += it }
        deliverInputTo { typed.append(it) }
        try {
            chordKey("c", ctrl = true, meta = false, shift = false)
            assertEquals("\u0003", typed.toString(), "ctrl+C stopped interrupting the pane")
            typed.clear()
            chordKey("A", ctrl = true, meta = false, shift = true)
            assertEquals("\u0001", typed.toString(), "ctrl+shift+A stopped producing its control byte")
            assertTrue(chords.isEmpty(), "a control chord was taken for a copy")
        } finally {
            deliverChordsTo(null)
            deliverInputTo(null)
            focusInput(false)
        }
    }

    // The other half of the same defect, and the one a browser feels: every `⌘`/Super chord with
    // a letter in it was turned into a control byte and `preventDefault`ed, so `⌘T`, `⌘W` and
    // `⌘L` both interrupted the pane and never reached the browser.
    @Test
    fun aCommandChordThatIsNotCopyOrPasteIsLeftEntirelyToTheBrowser() {
        installInput()
        focusInput(true)
        drainInput()
        val chords = mutableListOf<PaneChord>()
        val typed = StringBuilder()
        deliverChordsTo { chords += it }
        deliverInputTo { typed.append(it) }
        try {
            for (key in listOf("t", "w", "l", "r")) {
                assertTrue(
                    chordKey(key, ctrl = false, meta = true, shift = false),
                    "the browser's own command-$key was swallowed by the pane",
                )
            }
            assertEquals("", typed.toString(), "a command chord was sent to the pane as a control byte")
            assertTrue(chords.isEmpty(), "a command chord was taken for a copy")
        } finally {
            deliverChordsTo(null)
            deliverInputTo(null)
            focusInput(false)
        }
    }
}
