package dev.kampr.conversation.git

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.AwaitPointerEventScope
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.pointerInput
import dev.kampr.shared.review.ReviewSide

data class Spot(val entry: String, val ref: LineRef, val half: ReviewSide?)

// The line numbers of the list under it. A press picks a line and a drag picks as far as it goes: at
// once for a pointer, and after a hold for a finger, whose drag is otherwise the scroll.
//
// On the list and not on each row, because a drag outlives the row it began on, and before the rows
// see it, so neither the scroll nor the text selection takes it first.
internal fun Modifier.picksLines(key: Any, spot: (Offset, near: Spot?) -> Spot?, press: (Spot) -> Unit, drag: (from: Spot, to: Spot) -> Unit): Modifier = pointerInput(key) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        val from = spot(down.position, null) ?: return@awaitEachGesture
        if (down.type == PointerType.Mouse) {
            down.consume()
        } else {
            val moved = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) { released(down.position) }
            if (moved == false) return@awaitEachGesture
            if (moved == true) return@awaitEachGesture press(from)
            drag(from, from)
        }
        var to = from
        while (true) {
            val change = awaitPointerEvent(PointerEventPass.Initial).changes.first()
            change.consume()
            if (!change.pressed) break
            val over = spot(change.position, from)?.takeIf { it.entry == from.entry } ?: continue
            if (over != to) {
                to = over
                drag(from, to)
            }
        }
        if (to == from && down.type == PointerType.Mouse) press(from)
    }
}

// True for a finger that came up where it went down, false for one that went to scroll.
private suspend fun AwaitPointerEventScope.released(at: Offset): Boolean {
    while (true) {
        val change = awaitPointerEvent(PointerEventPass.Initial).changes.first()
        if ((change.position - at).getDistance() > viewConfiguration.touchSlop) return false
        if (!change.pressed) {
            change.consume()
            return true
        }
    }
}

// The list's item under `y`. A header stuck to the top is drawn over the rows it covers, and it is
// the lower index of the two.
internal fun LazyListState.itemAt(y: Float): Int? = layoutInfo.visibleItemsInfo
    .filter { y >= it.offset - layoutInfo.viewportStartOffset && y < it.offset - layoutInfo.viewportStartOffset + it.size }
    .minOfOrNull { it.index }
