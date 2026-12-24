package dev.kampr.terminal.view

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.touchable
import dev.kampr.terminal.render.Selection
import kotlin.math.min
import kotlin.math.roundToInt

// A fingertip's worth, all of it outside the selection: the text being chosen stays in view beside
// the finger that is choosing it.
private val HANDLE = 44.dp
private val DOT = 12.dp

private const val MARGIN = 4f

// Placed at a cell's own pixel, and then held inside the box it is drawn in. A selection near the
// right-hand edge puts its start column most of a screen across, and the pill is as wide as three
// buttons: unclamped it hung 182 dp of itself past a 411 dp phone, so the one affordance a long
// press exists to offer was off the screen exactly where a right thumb lands.
//
// The box runs under the header and the key row, so a caller that knows where the visible band is
// hands it over, and a placement with no room below it goes to `above` instead: a long press on
// claude's composer, the last rows of a phone, drew Paste under the key row.
internal fun Modifier.atPixels(
    x: Float,
    y: Float,
    above: Float = y,
    top: Float = 0f,
    bottom: Float = Float.POSITIVE_INFINITY,
) = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints)
    fun hold(at: Float, size: Int, room: Float, floor: Float = 0f): Int {
        val least = floor + MARGIN
        return at.coerceIn(least, (room - size - MARGIN).coerceAtLeast(least)).roundToInt()
    }
    val left = if (constraints.hasBoundedWidth) hold(x, placeable.width, constraints.maxWidth.toFloat()) else x.roundToInt()
    val room = if (constraints.hasBoundedHeight) min(bottom, constraints.maxHeight.toFloat()) else bottom
    val wanted = if (y + placeable.height + MARGIN > room && above - placeable.height - MARGIN >= top) above - placeable.height else y
    val placed = if (room.isFinite()) hold(wanted, placeable.height, room, top) else wanted.roundToInt()
    layout(placeable.width, placeable.height) {
        placeable.place(left, placed)
    }
}

@Composable
fun SelectionLayer(
    selection: Selection,
    originX: Float,
    originY: Float,
    cellWidth: Float,
    cellHeight: Float,
    accent: Color,
    view: TerminalViewState,
    probe: GridProbe,
    onCopy: () -> Unit,
    onPaste: (() -> Unit)?,
    onBlock: () -> Unit,
    block: Boolean,
    visibleTop: Float = 0f,
    visibleBottom: Float = Float.POSITIVE_INFINITY,
) {
    val tokens = Kampr.tokens
    val start = selection.start
    val end = selection.end
    val startX = originX + start.col * cellWidth
    val startY = originY + start.row * cellHeight
    val endX = originX + (end.col + 1) * cellWidth
    val endY = originY + (end.row + 1) * cellHeight

    Handle(Offset(startX, startY + cellHeight / 2f), true, accent, tokens.color.onAccent, view, probe)
    Handle(Offset(endX, endY - cellHeight / 2f), false, accent, tokens.color.onAccent, view, probe)

    // The pill sits below the selection, not above it: above is where the text the operator is
    // reading lives, and a three-button pill over it is the selection covering itself. Below is
    // the end of the record, and the pill goes above only when the selection is low enough that
    // there is no below.
    Row(
        Modifier
            .atPixels(startX, endY + 8f, above = startY - 8f, top = visibleTop, bottom = visibleBottom)
            .background(tokens.color.raise, RoundedCornerShape(tokens.radii.md))
            .edge(tokens.card, RoundedCornerShape(tokens.radii.md)),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Box(
            Modifier
                .touchable()
                .action("Copy the selection", onCopy)
                .padding(horizontal = 14.dp, vertical = 9.dp),
            contentAlignment = androidx.compose.ui.Alignment.Center,
        ) {
            KText("Copy", tokens.type.buttonSmall, tokens.color.text)
        }
        // The terminal's context menu is this pill, and paste is what a long press on a terminal is
        // for. Absent rather than present-and-refusing on a read-only device, like every other
        // write affordance. It is not about the selection — a terminal has nothing to replace —
        // so it sits beside Copy rather than acting on what Copy would take.
        if (onPaste != null) {
            Box(
                Modifier
                    .touchable()
                    .action("Paste the clipboard into the pane", onPaste)
                    .padding(horizontal = 14.dp, vertical = 9.dp),
                contentAlignment = androidx.compose.ui.Alignment.Center,
            ) {
                KText("Paste", tokens.type.buttonSmall, tokens.color.text)
            }
        }
        view.words?.takeIf { it.here == selection }?.let { words ->
            words.narrower?.let { Step("−", "Select less") { view.select(it) } }
            words.wider?.let { Step("+", "Select more") { view.select(it) } }
        }
        Box(
            Modifier
                .touchable()
                .action(
                    if (block) "Select by line instead of by column" else "Select by column instead of by line",
                    onBlock,
                )
                .padding(horizontal = 14.dp, vertical = 9.dp),
            contentAlignment = androidx.compose.ui.Alignment.Center,
        ) {
            KText(if (block) "Linear" else "Block", tokens.type.buttonSmall, tokens.color.dim)
        }
    }
}

@Composable
private fun Step(glyph: String, spoken: String, onClick: () -> Unit) {
    Box(
        Modifier
            .touchable()
            .action(spoken, onClick)
            .padding(horizontal = 14.dp, vertical = 9.dp),
        contentAlignment = androidx.compose.ui.Alignment.Center,
    ) {
        KText(glyph, Kampr.tokens.type.buttonSmall, Kampr.tokens.color.text)
    }
}

// The dot flanks the selection with its near edge on the cell's, so the glyphs it marks stay
// readable. At the edge of the surface the box is held inside it and the dot stays where it belongs.
@Composable
private fun Handle(tip: Offset, start: Boolean, accent: Color, outline: Color, view: TerminalViewState, probe: GridProbe) {
    // Nothing the drag changes may key the pointer input: a drag moves the selection, the selection
    // moves the handle, and a changed key tears the gesture down after one cell.
    var corner by remember { mutableStateOf(Offset.Zero) }
    Box(
        Modifier
            .layout { measurable, constraints ->
                val placeable = measurable.measure(constraints)
                val x = if (start) tip.x - placeable.width else tip.x
                val y = tip.y - placeable.height / 2f
                val held = if (constraints.hasBoundedWidth) x.coerceIn(0f, (constraints.maxWidth - placeable.width).coerceAtLeast(0).toFloat()) else x
                corner = Offset(held, y)
                layout(placeable.width, placeable.height) { placeable.place(held.roundToInt(), y.roundToInt()) }
            }
            .named(if (start) "Selection start handle" else "Selection end handle")
            .size(HANDLE)
            .pointerInput(start) {
                awaitEachGesture {
                    awaitFirstDown().consume()
                    val from = view.selection ?: return@awaitEachGesture
                    val fixed = if (start) from.end else from.start
                    val moving = probe.centreOf(if (start) from.start else from.end)
                    followPointer(view, probe, moving, relative = true) { view.selection = from.copy(anchor = fixed, head = it) }
                }
            }
            .drawBehind {
                val radius = DOT.toPx() / 2f
                val centre = Offset(tip.x + if (start) -radius else radius, tip.y) - corner
                drawCircle(accent, radius, centre)
                drawCircle(outline, radius, centre, style = Stroke(1.5.dp.toPx()))
            },
    )
}
