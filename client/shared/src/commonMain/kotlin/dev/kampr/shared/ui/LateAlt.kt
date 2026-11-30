package dev.kampr.shared.ui

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import kotlin.time.TimeSource

// A chord's alt let go of just before its return, by a hand or by a keyboard shared over a network,
// arrives as a bare return, which sends the message it was to open a line in. Only an alt nothing
// else was typed under counts, so a character alt composed is never one.
//
// `PaneTextInput.wasmJs.kt` holds the same two times: the browser's terminal reads the DOM itself,
// releases included.
class LateAlt(private val now: () -> Long = sinceStart()) {
    private var down: Long? = null
    private var up: Long? = null

    // Told every key event; whether this one is a key alt was meant for.
    fun meant(event: KeyEvent): Boolean {
        if (event.key == Key.AltLeft || event.key == Key.AltRight) {
            when (event.type) {
                KeyEventType.KeyDown -> {
                    down = now()
                    up = null
                }

                KeyEventType.KeyUp -> {
                    up = down?.let { now() }
                    down = null
                }
            }
            return false
        }
        if (event.type != KeyEventType.KeyDown || event.key in MODIFIERS) return false
        val late = within(down, HELD_MS) || within(up, LATE_MS)
        down = null
        up = null
        return event.isAltPressed || late
    }

    private fun within(since: Long?, ms: Long) = since != null && now() - since <= ms

    companion object {
        const val LATE_MS = 250L

        // From the press where no release is heard: one let go of in another window, and every one
        // in a browser, which tells a text field of no key going up (BrowserLateAltTest).
        const val HELD_MS = 1_000L

        private val MODIFIERS = listOf(Key.ShiftLeft, Key.ShiftRight, Key.CtrlLeft, Key.CtrlRight, Key.MetaLeft, Key.MetaRight)

        private fun sinceStart(): () -> Long {
            val origin = TimeSource.Monotonic.markNow()
            return { origin.elapsedNow().inWholeMilliseconds }
        }
    }
}
