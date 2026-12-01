package dev.kampr.mosaic

import androidx.compose.runtime.Immutable
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.TILE_WHOLE
import dev.kampr.shared.model.TileNode

const val MAX_CELLS = 4

// A tab opened whole may hold more than the operator would put together by hand; it is drawn as its
// own split tree, so the grid's limit is not its limit.
const val MAX_TAB_CELLS = 8

// A cell narrower than this stops being a terminal and starts being a column of hyphens. Two of
// them plus the gap is the whole test for whether the window can hold a second column.
val MIN_CELL_WIDTH = 380.dp

@Immutable
data class MosaicShape(val perRow: List<Int>) {
    val cols: Int get() = perRow.maxOrNull() ?: 1
    val rows: Int get() = perRow.size
    val cells: Int get() = perRow.sum()
}

// 2x2 when the window can hold two readable columns, a single stack when it cannot or when the
// panes were split downwards. Three panes on two columns give the last one the full width rather
// than leaving a hole where a pane isn't.
fun mosaicShape(count: Int, width: Dp, stacked: Boolean = false): MosaicShape {
    val n = count.coerceIn(1, MAX_CELLS)
    if (n == 1 || stacked || width < MIN_CELL_WIDTH * 2) return MosaicShape(List(n) { 1 })
    val rows = mutableListOf<Int>()
    var left = n
    while (left > 0) {
        rows += minOf(2, left)
        left -= 2
    }
    return MosaicShape(rows)
}

// The grid as the split tree it amounts to, so one layout draws it and a tab alike.
fun MosaicShape.tree(panes: List<String>): TileNode {
    var at = 0
    return evenly(perRow.map { row -> evenly(List(row) { TileNode.Leaf(panes[at++]) }, down = false) }, down = true)
}

private fun evenly(nodes: List<TileNode>, down: Boolean): TileNode = when (nodes.size) {
    1 -> nodes.single()
    else -> TileNode.Split(down, TILE_WHOLE / nodes.size, nodes.first(), evenly(nodes.drop(1), down))
}

private const val SEPARATOR = ' '

// The arrangement is the ordered set of panes, and the shape follows from it and the window —
// a saved layout that also pinned a geometry would be wrong on the next screen it opened on.
fun encodeArrangement(panes: List<String>): String = panes.joinToString(SEPARATOR.toString())

fun decodeArrangement(saved: String?): List<String> = saved?.split(SEPARATOR)?.filter { it.isNotBlank() }?.take(MAX_CELLS).orEmpty()
