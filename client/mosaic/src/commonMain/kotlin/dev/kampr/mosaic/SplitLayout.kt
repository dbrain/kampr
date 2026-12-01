package dev.kampr.mosaic

import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.Placeable
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.TileDivider
import dev.kampr.shared.model.TileLayout
import dev.kampr.shared.model.TileLeast
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.model.TileRect
import dev.kampr.shared.model.leaves
import dev.kampr.shared.model.placed
import dev.kampr.shared.model.splits
import kotlinx.coroutines.delay
import kotlin.math.roundToInt

internal val GAP = 1.dp

// What a drag leaves of a cell. Two columns are only dealt out where each is a terminal's width
// (MIN_CELL_WIDTH); somebody dragging one narrower has asked for a sidebar, and this is where a
// sidebar stops being one.
internal val DRAG_LEAST = DpSize(240.dp, 120.dp)
internal val PHONE_DRAG_LEAST = DpSize(150.dp, 96.dp)

// How long a held divider rests before the cells beside it are laid out at their new size.
private const val REST_MS = 120L

// Every cell of a split tree and the dividers between them, in one layout: a divider that moves
// re-places cells and recomposes nothing in them.
@Composable
internal fun SplitLayout(
    tree: TileNode,
    ratio: (String) -> Int?,
    onRatio: (String, Int?) -> Unit,
    title: (String) -> String,
    modifier: Modifier = Modifier,
    least: DpSize = DRAG_LEAST,
    cell: @Composable (String, moving: () -> Boolean) -> Unit,
) {
    val density = LocalDensity.current
    val chosen by rememberUpdatedState(ratio)
    val shown by rememberUpdatedState(tree)
    val room by rememberUpdatedState(least)
    var size by remember { mutableStateOf(IntSize.Zero) }
    val laid by remember(density) { derivedStateOf { shown.laidOut(size, density, room, chosen) } }
    val origin = remember { arrayOfNulls<LayoutCoordinates>(1) }
    var moving by remember { mutableStateOf(false) }
    var moves by remember { mutableIntStateOf(0) }
    LaunchedEffect(moves) {
        delay(REST_MS)
        moving = false
    }

    val splits = tree.splits()
    Layout(
        modifier = modifier.onSizeChanged { size = it }.onPlaced { origin[0] = it },
        content = {
            for (id in tree.leaves()) key(id) { Box { cell(id) { moving } } }
            for ((path, split) in splits) {
                key("split", path, split.down) {
                    Box {
                        SplitDivider(
                            split = split,
                            placed = { laid.dividers.firstOrNull { it.path == path } },
                            origin = { origin[0] },
                            title = title,
                            onMoving = { on ->
                                moving = on
                                moves++
                            },
                            onRatio = { onRatio(path, it) },
                        )
                    }
                }
            }
        },
    ) { measurables, constraints ->
        val here = IntSize(constraints.maxWidth, constraints.maxHeight)
        val layout = tree.laidOut(here, this, least, ratio)
        val cells = layout.cells.values.zip(measurables) { rect, measurable ->
            measurable.measure(Constraints.fixed(rect.width.roundToInt(), rect.height.roundToInt())) to rect
        }
        val bars = layout.dividers.zip(measurables.drop(cells.size)) { divider, measurable -> bar(divider, measurable) }
        layout(here.width, here.height) {
            for ((placeable, rect) in cells) placeable.place(rect.left.roundToInt(), rect.top.roundToInt())
            for ((placeable, at) in bars) placeable.place(at.first, at.second)
        }
    }
}

private fun TileNode.laidOut(size: IntSize, density: Density, least: DpSize, ratio: (String) -> Int?): TileLayout = with(density) {
    placed(
        TileRect(0f, 0f, size.width.toFloat(), size.height.toFloat()),
        GAP.roundToPx().toFloat(),
        TileLeast(least.width.toPx(), least.height.toPx()),
        ratio,
    )
}

private fun Density.bar(divider: TileDivider, measurable: Measurable): Pair<Placeable, Pair<Int, Int>> {
    val hit = (HIT_BEFORE + HIT_AFTER).roundToPx()
    val before = (if (divider.down) HIT_BEFORE else (HIT_BEFORE + HIT_AFTER) / 2).roundToPx()
    val at = divider.at.roundToInt() - before
    return if (divider.down) {
        measurable.measure(Constraints.fixed(divider.area.width.roundToInt(), hit)) to (divider.area.left.roundToInt() to at)
    } else {
        measurable.measure(Constraints.fixed(hit, divider.area.height.roundToInt())) to (at to divider.area.top.roundToInt())
    }
}
