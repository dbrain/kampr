package dev.kampr.shared.ui

// One thing the page has one of — the keyboard, the clipboard — and every pane on screen that asks
// for it. Panes come and go in either order, so letting go is by claim: one that leaves late takes
// nothing from the one that came after it, and gives it back to the one that was there before.
class Claims<T : Any> {
    private val claims = mutableListOf<T>()

    val holder: T? get() = claims.lastOrNull()

    fun take(claim: T) {
        claims.remove(claim)
        claims.add(claim)
    }

    fun release(claim: T): Boolean = claims.remove(claim)
}
