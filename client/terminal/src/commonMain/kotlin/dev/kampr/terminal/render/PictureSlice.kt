package dev.kampr.terminal.render

import androidx.compose.ui.unit.IntRect
import kotlin.math.min
import kotlin.math.roundToInt

data class Slice(val src: IntRect, val dst: IntRect)

// The picture fitted into its box keeping its shape and centred, as kitty fits a placeholder's
// (docs/32), and what of it lies under cells [from, to) of box row `row`. Each edge is rounded
// on its own so that neighbouring runs and rows meet without a seam.
fun pictureSlice(
    width: Int,
    height: Int,
    boxCols: Int,
    boxRows: Int,
    cellWidth: Float,
    cellHeight: Float,
    boxX: Float,
    boxY: Float,
    row: Int,
    from: Int,
    to: Int,
): Slice? {
    if (width <= 0 || height <= 0) return null
    val boxWidth = boxCols * cellWidth
    val boxHeight = boxRows * cellHeight
    val scale = min(boxWidth / width, boxHeight / height)
    if (!(scale > 0f)) return null
    val left = (boxWidth - width * scale) / 2f
    val top = (boxHeight - height * scale) / 2f
    val x0 = maxOf(from * cellWidth, left)
    val x1 = minOf(to * cellWidth, left + width * scale)
    val y0 = maxOf(row * cellHeight, top)
    val y1 = minOf((row + 1) * cellHeight, top + height * scale)
    if (x1 <= x0 || y1 <= y0) return null
    val src = IntRect(
        ((x0 - left) / scale).roundToInt().coerceIn(0, width),
        ((y0 - top) / scale).roundToInt().coerceIn(0, height),
        ((x1 - left) / scale).roundToInt().coerceIn(0, width),
        ((y1 - top) / scale).roundToInt().coerceIn(0, height),
    )
    val dst = IntRect((boxX + x0).roundToInt(), (boxY + y0).roundToInt(), (boxX + x1).roundToInt(), (boxY + y1).roundToInt())
    if (src.isEmpty || dst.isEmpty) return null
    return Slice(src, dst)
}
