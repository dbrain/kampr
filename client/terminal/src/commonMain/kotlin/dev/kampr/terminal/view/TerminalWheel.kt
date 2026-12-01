package dev.kampr.terminal.view

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.isCtrlPressed
import androidx.compose.ui.input.pointer.isMetaPressed
import androidx.compose.ui.input.pointer.isShiftPressed
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.kampr.terminal.input.PaneScroll
import kotlin.math.ln
import kotlin.math.pow
import kotlin.math.roundToInt

// A notch is three rows, the way a terminal emulator moves.
internal const val WHEEL_ROWS = 3f

// One wheel click is one step of this much zoom. Small enough that a click is a nudge rather than
// a jump, since a wheel is the only continuous zoom a mouse has.
internal const val ZOOM_PER_CLICK = 1.1f

// The magnitude of `scrollDelta` belongs to the host, and the hosts disagree by two orders of
// magnitude: AWT and Android hand over wheel *clicks* — `1.0`, or a fraction of one from a precise
// trackpad — while CMP's web backend passes the DOM's `deltaY` through untouched
// (`ComposeWindowInternal.onWheelEvent`, 1.11.1, #562): 100 CSS px for a notch in Chrome, a few px an
// event from a trackpad. The conversation's list moves 1 dp for each of those, so here they are
// the same distance in rows of this grid. Clamping every web event to one three-row notch left a
// Chrome notch at three rows beside a conversation that moved a hundred dp.
internal expect val wheelDeltaIsPixels: Boolean

private fun Density.rowsOf(delta: Float, cell: Float): Float = when {
    cell <= 0f -> 0f
    wheelDeltaIsPixels -> delta.dp.toPx() / cell
    else -> (delta * WHEEL_ROWS).coerceIn(-WHEEL_ROWS, WHEEL_ROWS)
}

// The fraction of a row a stream of small deltas has asked for and not yet been given. A terminal
// moves by the row: spending each fraction as it came glided the surface through positions that
// cut every row on screen through its glyphs.
private class WholeRows {
    private var carried = 0f

    fun take(rows: Float): Int {
        if (carried != 0f && (carried > 0f) != (rows > 0f)) carried = 0f
        carried += rows
        val whole = carried.toInt()
        carried -= whole
        return whole
    }
}

// A browser sends a touchpad pinch as ctrl+wheel pixels, a hundred times the logarithm of how far
// the fingers spread, many events to the gesture.
private const val PINCH_PX = 100f

// A fraction of a click is a fraction of a step, and no single event is worth more than one
// however large a number the host put in it. Negated because the wheel away from the reader — the direction that walks into history — is the
// direction every browser and every editor zooms in.
internal fun zoomStep(delta: Float, pixels: Boolean = wheelDeltaIsPixels): Float {
    val clicks = if (pixels) delta / (PINCH_PX * ln(ZOOM_PER_CLICK)) else delta
    return ZOOM_PER_CLICK.pow(-clicks.coerceIn(-1f, 1f))
}

// A wheel has no press and no release, so a pause is what ends the stream its axis was read from.
private const val STREAM_MS = 120L

// The wheel goes through `TerminalViewState.scrollBy` — the same call the finger makes — so the
// clamps, the caret floor and `following` have exactly one implementation between them. A second
// path with its own arithmetic is how #175 and #177 happened.
//
// It is its own `pointerInput` because `terminalGestures` opens with `awaitFirstDown`, and a wheel
// never presses anything.
internal suspend fun PointerInputScope.terminalWheel(
    view: TerminalViewState,
    probe: GridProbe,
    presets: () -> ZoomPresets,
    toPane: () -> PaneScroll?,
) {
    val across = WholeRows()
    val down = WholeRows()
    val lock = AxisLock()
    var heard = 0L
    awaitPointerEventScope {
        while (true) {
            val event = awaitPointerEvent()
            if (event.type != PointerEventType.Scroll) continue
            var dx = 0f
            var dy = 0f
            for (change in event.changes) {
                dx += change.scrollDelta.x
                dy += change.scrollDelta.y
                change.consume()
            }
            // The pinch in `terminalGestures` needs two *pressed* pointers, and a touchpad pinch
            // presses nothing — it arrives here, as a scroll with ctrl held, because that is what
            // a browser synthesises for one. So this single branch is the touchpad's pinch and the
            // mouse's only zoom at once, and a mouse had no zoom at all before it.
            if (event.keyboardModifiers.isCtrlPressed || event.keyboardModifiers.isMetaPressed) {
                if (dy != 0f) view.setZoom(view.zoom * zoomStep(dy), presets())
                continue
            }
            // A browser turns shift+wheel into its own horizontal axis; a desktop toolkit leaves
            // it on the vertical one. Reading both is what makes it the same gesture on both.
            if (event.keyboardModifiers.isShiftPressed && dx == 0f) {
                dx = dy
                dy = 0f
                lock.reset()
            }
            val now = event.changes.first().uptimeMillis
            if (now - heard > STREAM_MS) lock.reset()
            heard = now
            val along = lock.take(Offset(dx, dy))
            dx = along.x
            dy = along.y
            val cols = if (dx == 0f) 0 else across.take(rowsOf(dx, probe.cellWidth))
            val rows = if (dy == 0f) 0 else down.take(rowsOf(dy, probe.cellHeight))
            if (cols == 0 && rows == 0) continue
            // Negated on both axes: the wheel says where the *content* goes, a drag says where the
            // surface goes, and `scrollBy` speaks the drag's language.
            val left = view.scrollBy(-cols * probe.cellWidth, -rows * probe.cellHeight)
            // The surface had nothing left to give, so the notch belongs to whatever is drawing the
            // pane. Asked of the clamp rather than of the model: a pane that keeps no ring can
            // still be zoomed past its own viewport, and that scroll is Kampr's until it runs out.
            //
            // Down as well as up, and for the same reason. A pane scrolled up by this path moved
            // inside the program rather than inside Kampr, so nothing here can bring it back —
            // only the notch the other way, sent the same route.
            val program = toPane()
            if (program != null && left != 0f) {
                val cell = probe.screenCellAt(event.changes.first().position)
                program.wheel(rows = (left / probe.cellHeight).roundToInt(), col = cell.col, row = cell.row)
            }
        }
    }
}
