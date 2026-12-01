package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import kotlin.math.roundToInt

@Immutable
data class TileRect(val left: Float, val top: Float, val width: Float, val height: Float) {
    val right: Float get() = left + width
    val bottom: Float get() = top + height
}

// One split's divider where it landed. `path` is the way down from the root, a 0 or a 1 per split,
// and `at` is where its gap starts along the axis it divides.
@Immutable
data class TileDivider(
    val path: String,
    val down: Boolean,
    val area: TileRect,
    val at: Float,
    val ratio: Int,
    val low: Int,
    val high: Int,
    val before: List<String>,
    val after: List<String>,
    private val gap: Float,
) {
    private val start: Float get() = if (down) area.top else area.left
    private val room: Float get() = (if (down) area.height else area.width) - gap

    fun ratioAt(at: Float): Int = if (room <= 0f) ratio else ((at - start) / room * TILE_WHOLE).roundToInt().coerceIn(low, high)

    fun moved(by: Float): Int = ratioAt(at + by)
}

@Immutable
data class TileLayout(val cells: Map<String, TileRect>, val dividers: List<TileDivider>)

@Immutable
data class TileLeast(val width: Float, val height: Float)

private fun TileNode.least(down: Boolean, least: TileLeast, gap: Float): Float = when (this) {
    is TileNode.Leaf -> if (down) least.height else least.width

    is TileNode.Split -> {
        val a = first.least(down, least, gap)
        val b = second.least(down, least, gap)
        if (this.down == down) a + gap + b else maxOf(a, b)
    }
}

// A split's own ratio is always allowed, however little room there is: the least size only stops a
// divider from being moved somewhere worse, and never moves one nobody touched.
fun TileNode.placed(area: TileRect, gap: Float, least: TileLeast, chosen: (String) -> Int? = { null }): TileLayout {
    val cells = LinkedHashMap<String, TileRect>()
    val dividers = mutableListOf<TileDivider>()
    fun place(node: TileNode, path: String, area: TileRect) {
        when (node) {
            is TileNode.Leaf -> cells[node.pane] = area

            is TileNode.Split -> {
                val room = ((if (node.down) area.height else area.width) - gap).coerceAtLeast(0f)
                fun share(of: Float): Int = if (room <= 0f) TILE_WHOLE else (of / room * TILE_WHOLE).roundToInt()
                val low = minOf(share(node.first.least(node.down, least, gap)), node.ratio)
                val high = maxOf(TILE_WHOLE - share(node.second.least(node.down, least, gap)), node.ratio)
                val ratio = (chosen(path) ?: node.ratio).coerceIn(low, high)
                val first = (room * ratio / TILE_WHOLE).roundToInt().toFloat()
                val at = (if (node.down) area.top else area.left) + first
                dividers += TileDivider(path, node.down, area, at, ratio, low, high, node.first.leaves(), node.second.leaves(), gap)
                if (node.down) {
                    place(node.first, path + "0", area.copy(height = first))
                    place(node.second, path + "1", area.copy(top = at + gap, height = room - first))
                } else {
                    place(node.first, path + "0", area.copy(width = first))
                    place(node.second, path + "1", area.copy(left = at + gap, width = room - first))
                }
            }
        }
    }
    place(this, "", area)
    return TileLayout(cells, dividers)
}

// The tree without its ratios: which panes, cut which way.
fun TileNode.outline(): String = when (this) {
    is TileNode.Leaf -> pane
    is TileNode.Split -> "${if (down) "d" else "r"}(${first.outline()} ${second.outline()})"
}

fun TileNode.splits(path: String = ""): List<Pair<String, TileNode.Split>> = when (this) {
    is TileNode.Leaf -> emptyList()
    is TileNode.Split -> listOf(path to this) + first.splits(path + "0") + second.splits(path + "1")
}

// How many columns by rows the whole tree spans, from what each pane's own grid measures.
fun TileNode.span(of: (String) -> Pair<Int, Int>): Pair<Int, Int> = when (this) {
    is TileNode.Leaf -> of(pane)

    is TileNode.Split -> {
        val (aw, ah) = first.span(of)
        val (bw, bh) = second.span(of)
        if (down) maxOf(aw, bw) to ah + bh else aw + bw to maxOf(ah, bh)
    }
}
