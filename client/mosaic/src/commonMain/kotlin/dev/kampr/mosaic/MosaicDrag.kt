package dev.kampr.mosaic

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlin.math.abs

private data class CellRect(val left: Float, val top: Float, val right: Float, val bottom: Float) {
    val midX: Float get() = (left + right) / 2
    val midY: Float get() = (top + bottom) / 2

    fun holds(x: Float, y: Float): Boolean = x >= left && x < right && y >= top && y < bottom
}

// Where each cell actually ended up, in window coordinates. The shape is computed from the count
// and the window, so nothing else in the mosaic knows where a cell is — and a drag has to.
@Stable
class MosaicDrag {
    private val rects = HashMap<String, CellRect>()

    var held: String? by mutableStateOf(null)
        private set

    fun place(paneId: String, left: Float, top: Float, right: Float, bottom: Float) {
        rects[paneId] = CellRect(left, top, right, bottom)
    }

    fun forget(paneId: String) {
        rects.remove(paneId)
    }

    fun at(x: Float, y: Float): String? = rects.entries.firstOrNull { it.value.holds(x, y) }?.key

    // The nearest cell that way, measured between middles and preferring one in the same row or column.
    fun beside(paneId: String, dx: Int, dy: Int): String? {
        val from = rects[paneId] ?: return null
        return rects.entries.filter { it.key != paneId }
            .mapNotNull { (id, rect) ->
                val along = (rect.midX - from.midX) * dx + (rect.midY - from.midY) * dy
                val across = abs((rect.midX - from.midX) * dy) + abs((rect.midY - from.midY) * dx)
                if (along > 1f && along >= across / 2) id to along + across * 2 else null
            }
            .minByOrNull { it.second }
            ?.first
    }

    fun start(paneId: String) {
        held = paneId
    }

    fun drag(x: Float, y: Float): String? = at(x, y)

    fun end() {
        held = null
    }
}
