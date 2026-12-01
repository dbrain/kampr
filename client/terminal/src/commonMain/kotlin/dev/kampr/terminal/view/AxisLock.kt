package dev.kampr.terminal.view

import androidx.compose.ui.geometry.Offset
import kotlin.math.abs

// Neither a thumb nor a trackpad moves straight, and every stray pixel sideways pans a wide grid and
// takes the axis from the caret. One axis owns the gesture while it clearly leads, and loses it only
// to a hand that has turned: the other has to outrun it over the last few events. A diagonal leads
// with neither and moves both.
internal class AxisLock {
    private enum class Axis { Both, Across, Down }

    private var axis = Axis.Both
    private var across = 0f
    private var down = 0f

    fun take(delta: Offset): Offset {
        across = across * MEMORY + abs(delta.x)
        down = down * MEMORY + abs(delta.y)
        val held = when (axis) {
            Axis.Both -> false
            Axis.Across -> across >= down
            Axis.Down -> down >= across
        }
        if (!held) {
            axis = when {
                down >= across * LEAD -> Axis.Down
                across >= down * LEAD -> Axis.Across
                else -> Axis.Both
            }
        }
        return along(delta)
    }

    fun along(delta: Offset): Offset = when (axis) {
        Axis.Both -> delta
        Axis.Across -> delta.copy(y = 0f)
        Axis.Down -> delta.copy(x = 0f)
    }

    fun reset() {
        axis = Axis.Both
        across = 0f
        down = 0f
    }
}

private const val MEMORY = 0.8f
private const val LEAD = 2f
