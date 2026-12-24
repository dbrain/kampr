package dev.kampr.terminal.view

import androidx.compose.ui.geometry.Offset
import dev.kampr.terminal.render.GridPoint
import kotlin.math.floor

// Pointer positions have to become cells against the geometry of the frame the finger is on, and
// that geometry moves with every pan. A gesture detector keyed on it would restart mid-drag, so it
// reads this holder instead.
class GridProbe {
    var originX = 0f
    var originY = 0f
    var cellWidth = 1f
    var cellHeight = 1f
    var cols = 1
    var totalRows = 1
    var historyRows = 0
    var contentTop = 0f
    var contentBottom = 0f

    fun pastEdge(y: Float): Float = when {
        y < contentTop -> contentTop - y
        y > contentBottom -> contentBottom - y
        else -> 0f
    }

    fun cellAt(position: Offset): GridPoint {
        val col = floor((position.x - originX) / cellWidth).toInt().coerceIn(0, cols - 1)
        val row = floor((position.y - originY) / cellHeight).toInt().coerceIn(0, totalRows - 1)
        return GridPoint(row, col)
    }

    fun centreOf(cell: GridPoint): Offset = Offset(originX + (cell.col + 0.5f) * cellWidth, originY + (cell.row + 0.5f) * cellHeight)

    // The cell as a row of the program's own screen, which is what a report to the program names:
    // the surface counts the ring above it as rows too.
    fun screenCellAt(position: Offset): GridPoint {
        val cell = cellAt(position)
        return GridPoint((cell.row - historyRows).coerceIn(0, (totalRows - historyRows - 1).coerceAtLeast(0)), cell.col)
    }
}
