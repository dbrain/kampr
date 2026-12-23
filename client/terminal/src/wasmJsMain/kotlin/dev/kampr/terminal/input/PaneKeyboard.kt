package dev.kampr.terminal.input

import dev.kampr.shared.ui.Claims

// Where the page's one input sends what it hears.
internal class PaneClaim(
    val holds: () -> Boolean,
    val type: (String) -> Unit,
    val key: (String) -> Unit,
    val chord: (PaneChord) -> Unit,
    val takesPictures: () -> Boolean,
)

// Every pane on screen has an input composed and the page has one, so the panes of a mosaic all
// act on it in whatever order they were laid out. What is heard goes to the holder inside the DOM
// event that carried it, with no frame to wait for (a hidden tab has none) and nothing kept: a key
// heard while no pane holds it is nobody's, and is dropped rather than handed to the next pane.
internal object PaneKeyboard {
    private val claims = Claims<PaneClaim>()

    val holder: PaneClaim? get() = claims.holder

    fun take(claim: PaneClaim) = moving { claims.take(claim) }

    fun release(claim: PaneClaim) {
        if (moving { claims.release(claim) }) settle(yieldToText = true)
    }

    fun ask(claim: PaneClaim, yieldToText: Boolean = false) {
        take(claim)
        settle(yieldToText)
    }

    fun idle() {
        if (holder == null) settle(yieldToText = true)
    }

    private fun settle(yieldToText: Boolean) = focusInput(holder?.holds?.invoke() == true, yieldToText)

    private fun <R> moving(change: () -> R): R {
        val before = holder
        return change().also { if (holder !== before) dropComposition() }
    }
}

private fun dropComposition() {
    js("(function () { var s = globalThis.__kamprInput; if (s) s.composed = null; })()")
}
