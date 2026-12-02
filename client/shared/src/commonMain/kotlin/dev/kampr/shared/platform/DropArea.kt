package dev.kampr.shared.platform

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Claims

private val OVER_EDGE = 3.dp
private const val OVER_WASH = 0.12f

internal class FileTaker(val area: DropArea?, val covered: () -> Boolean, val take: () -> (PickedFile) -> Unit)

// A part of the page whose dropped files are one surface's.
@Stable
class DropArea internal constructor() {
    internal var bounds = Rect.Zero
    internal var onDrop: () -> Unit = {}
    internal val takers = Claims<FileTaker>()

    // A drag that would land here is over the page.
    var over by mutableStateOf(false)
        internal set
}

// Set where something around a surface is its area, so that what it draws beside the surface, a
// mosaic cell's header, is the surface's too.
val LocalDropArea = staticCompositionLocalOf<DropArea?> { null }

private val areas = mutableListOf<DropArea>()

@Composable
fun rememberDropArea(onDrop: () -> Unit = {}): DropArea {
    val latest by rememberUpdatedState(onDrop)
    val area = remember { DropArea().also { it.onDrop = { latest() } } }
    DisposableEffect(area) {
        areas += area
        onDispose { areas -= area }
    }
    return area
}

@Composable
fun Modifier.dropArea(area: DropArea): Modifier {
    if (area === LocalDropArea.current) return this
    val accent = Kampr.tokens.color.accent
    return onGloballyPositioned { area.bounds = it.boundsInWindow() }.drawWithContent {
        drawContent()
        if (!area.over) return@drawWithContent
        val edge = OVER_EDGE.toPx()
        drawRect(accent, alpha = OVER_WASH)
        drawRect(accent, Offset(edge / 2, edge / 2), Size(size.width - edge, size.height - edge), style = Stroke(edge))
    }
}

// An area with nobody to take the file refuses it rather than passing it on; what is dropped beside
// every area is what a paste would be.
private fun dropTaker(at: Offset?): FileTaker? {
    val area = at?.let { areas.lastOrNull { area -> area.bounds.contains(at) } }
    return (if (area == null) pasteTargets.holder else area.takers.holder)?.takeIf { !it.covered() }
}

internal fun draggedOver(at: Offset?): Boolean {
    val taker = dropTaker(at)
    for (area in areas) area.over = area === taker?.area
    return taker != null
}

internal fun dragLeft() {
    for (area in areas) area.over = false
}

internal fun droppedAt(at: Offset?): ((PickedFile) -> Unit)? {
    dragLeft()
    val taker = dropTaker(at) ?: return null
    return taker.take().also { taker.area?.onDrop?.invoke() }
}
