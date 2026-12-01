package dev.kampr.mosaic

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntSize

private class LastSize(var size: IntSize? = null)

// While a divider is moving, the surface keeps the size it was last laid out at and the cell slides
// over it: a transcript re-wraps all of its text at a new width, and a drag is a new width a frame.
// It hangs from the bottom, which is the end both a grid and a transcript are read from.
@Composable
internal fun Modifier.heldSize(held: () -> Boolean): Modifier {
    val last = remember { LastSize() }
    return layout { measurable, constraints ->
        val room = IntSize(constraints.maxWidth, constraints.maxHeight)
        val size = last.size?.takeIf { held() } ?: room
        last.size = size
        val placeable = measurable.measure(Constraints.fixed(size.width, size.height))
        layout(room.width, room.height) { placeable.place(0, room.height - size.height) }
    }
}
