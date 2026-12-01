package dev.kampr.terminal.view

import androidx.compose.runtime.withFrameNanos
import dev.kampr.terminal.input.PaneScroll
import kotlin.math.abs
import kotlin.math.exp

// How fast a fling dies, per second. Over time rather than over frames: counted by frames, a 120 Hz
// display coasts twice as fast for half as long.
private const val FRICTION = 3.7f
private const val STOPPED = 20f

// A program moves by the row, so the tail of a fling that a surface glides through would reach it
// as single rows dropping in long after the finger left.
private const val CRAWL_ROWS = 10f

internal suspend fun coast(view: TerminalViewState, probe: GridProbe, toPane: () -> PaneScroll?) {
    // A throw into a program carries at most a screenful past the finger: nobody sees how far it
    // has gone until it has answered, and its own scroll cannot be caught.
    var room = probe.contentBottom - probe.contentTop
    var last = withFrameNanos { it }
    while (abs(view.velocityX) > 1f || abs(view.velocityY) > 1f) {
        val now = withFrameNanos { it }
        val keep = exp(-FRICTION * (now - last) / 1e9f)
        last = now
        val travel = (1f - keep) / FRICTION
        val left = view.scrollBy(view.velocityX * travel, view.velocityY * travel)
        view.velocityX *= keep
        view.velocityY *= keep
        if (left != 0f) {
            val program = toPane()
            if (program == null || room <= 0f || abs(view.velocityY) < CRAWL_ROWS * probe.cellHeight) {
                view.velocityY = 0f
            } else {
                val cell = probe.screenCellAt(view.flungFrom)
                program.refused(left.coerceIn(-room, room), probe.cellHeight, cell.col, cell.row)
                room -= abs(left)
            }
        }
        if (abs(view.velocityX) < STOPPED) view.velocityX = 0f
        if (abs(view.velocityY) < STOPPED) view.velocityY = 0f
    }
}
