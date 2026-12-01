package dev.kampr.shared.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.TileLeast
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.model.TileRect
import dev.kampr.shared.model.lastLine
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.placed
import dev.kampr.shared.model.span
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.model.tabOf
import dev.kampr.shared.model.tileTree
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.PaneInfo
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

internal const val MAP_TAG = "pane map"

private const val ZOOM_MS = 280
private val MAP_BAR = 52.dp
private val MAP_EDGE = 16.dp
private val MAP_GAP = 8.dp
private val LABEL = 28.dp

// A character cell is about twice as tall as it is wide, which is what turns a grid's columns and
// rows into a shape.
private const val CELL_ASPECT = 0.5f

// A phone held upright would draw a desk's tab as a letterbox a thumb cannot hit, so there the tab
// is drawn taller than it is, its shares kept.
private const val FLATTEST = 0.85f

// The map stays up over the pane it is zooming into, so the pane is laid out by the time it shows.
@Composable
fun PaneMapLayer(state: AppState, herd: Herd, breakpoint: Breakpoint, surfaces: PaneSurfaces) {
    val here = (state.screen as? Screen.Pane)?.paneId
    val open = state.map.open
    val still = LocalReduceMotion.current
    var last by remember { mutableStateOf(emptyList<PaneInfo>()) }
    val tab = if (open && here != null) herd.tabOf(here) else last
    val zoom = remember { Animatable(1f) }
    val ids = tab.map { it.id }

    LaunchedEffect(open, ids, breakpoint) {
        if (!open) return@LaunchedEffect
        if (breakpoint == Breakpoint.Desktop) state.map.close() else state.map.show(tab)
    }
    SideEffect { if (open) last = tab }
    LaunchedEffect(open) {
        val motion = tween<Float>(ZOOM_MS, easing = FastOutSlowInEasing)
        if (open) {
            if (still) zoom.snapTo(0f) else zoom.animateTo(0f, motion)
        } else {
            if (still || here !in ids) zoom.snapTo(1f) else zoom.animateTo(1f, motion)
            last = emptyList()
        }
    }
    val tree = tileTree(tab) ?: return
    if (!open && still) return
    PaneMapScreen(
        tab = tab,
        tree = tree,
        here = here,
        store = state.store,
        surfaces = surfaces,
        zoom = { zoom.value },
        onOpen = { state.openPane(it) },
        onClose = state.map::close,
        modifier = if (open) Modifier.modal(state.map::close) else Modifier.clearAndSetSemantics { },
        takes = open,
    )
}

@Composable
fun PaneMapScreen(
    tab: List<PaneInfo>,
    tree: TileNode,
    here: String?,
    store: KamprStore,
    surfaces: PaneSurfaces,
    zoom: () -> Float,
    onOpen: (String) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    takes: Boolean = true,
) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val density = LocalDensity.current
    BoxWithConstraints(
        modifier
            .fillMaxSize()
            .testTag(MAP_TAG)
            // A press on the ground closes it, and none reaches the pane underneath.
            .then(if (takes) Modifier.pointerInput(onClose) { detectTapGestures { onClose() } } else Modifier)
            .drawBehind { drawRect(tokens.color.surface.copy(alpha = fade(zoom()))) },
    ) {
        val window = with(density) { Size(maxWidth.toPx(), maxHeight.toPx()) }
        val field = with(density) {
            Rect(
                (safe.left + MAP_EDGE).toPx(),
                (safe.top + MAP_BAR + 4.dp).toPx(),
                window.width - (safe.right + MAP_EDGE).toPx(),
                window.height - (safe.bottom + MAP_EDGE).toPx(),
            )
        }
        val frame = mapFrame(tree, field) { id ->
            val info = tab.firstOrNull { it.id == id }
            val grid = store.pane(id).cells
            (info?.cols ?: grid.cols) to (info?.rows?.takeIf { it > 0 } ?: grid.rows)
        }
        val laid = remember(tree, frame, density) { tree.placed(frame, with(density) { MAP_GAP.toPx() }, TileLeast(0f, 0f)) }
        val into = laid.cells[here]
        Box(
            Modifier.fillMaxSize().graphicsLayer {
                transformOrigin = TransformOrigin(0f, 0f)
                val at = zoom()
                alpha = fade(at)
                if (into != null && into.width > 0f && into.height > 0f) {
                    val x = into.left + into.width / 2
                    val y = into.top + into.height / 2
                    val scale = lerp(1f, max(window.width / into.width, window.height / into.height), at)
                    scaleX = scale
                    scaleY = scale
                    translationX = lerp(x, window.width / 2, at) - x * scale
                    translationY = lerp(y, window.height / 2, at) - y * scale
                }
            },
        ) {
            tab.forEachIndexed { index, info ->
                val rect = laid.cells[info.id] ?: return@forEachIndexed
                key(info.id) {
                    MapCell(
                        pane = store.pane(info.id),
                        info = info,
                        here = info.id == here,
                        place = "pane ${index + 1} of ${tab.size}",
                        surfaces = surfaces,
                        onOpen = if (takes) ({ onOpen(info.id) }) else null,
                        modifier = with(density) {
                            Modifier
                                .offset(rect.left.toDp(), rect.top.toDp())
                                .size(rect.width.toDp(), rect.height.toDp())
                        }.readingOrder(1f + index),
                    )
                }
            }
        }
        MapBar(tab, onClose, Modifier.graphicsLayer { alpha = (1f - zoom() * 2).coerceIn(0f, 1f) })
    }
}

private fun fade(zoom: Float): Float = 1f - ((zoom - 0.5f) / 0.5f).coerceIn(0f, 1f)

// The tab's own shape, as large as the field takes it and centred there.
internal fun mapFrame(tree: TileNode, field: Rect, grid: (String) -> Pair<Int, Int>): TileRect {
    val (cols, rows) = tree.span(grid)
    val shape = cols * CELL_ASPECT / rows.coerceAtLeast(1)
    val wide = if (field.height > field.width) min(shape, FLATTEST) else shape
    val width = min(field.width, field.height * wide).coerceAtLeast(0f)
    val height = min(field.height, width / wide.coerceAtLeast(0.01f)).coerceAtLeast(0f)
    return TileRect(
        (field.left + (field.width - width) / 2).roundToInt().toFloat(),
        (field.top + (field.height - height) / 2).roundToInt().toFloat(),
        width,
        height,
    )
}

@Composable
private fun MapBar(tab: List<PaneInfo>, onClose: () -> Unit, modifier: Modifier) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val first = tab.first()
    Row(
        modifier
            .fillMaxWidth()
            .readingOrder(0f)
            .height(MAP_BAR + safe.top)
            .absolutePadding(left = safe.left + MAP_EDGE, top = safe.top, right = safe.right + 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            val title = listOfNotNull(first.workspace, first.tab).joinToString(" · ").ifEmpty { "This tab" }
            KText(title, tokens.type.paneTitle, tokens.color.text, Modifier.weight(1f, fill = false).asHeading())
            KText("${tab.size} panes", tokens.type.caption, tokens.color.mute)
        }
        CloseAction("Close the map", onClose)
    }
}

@Composable
private fun MapCell(
    pane: PaneState,
    info: PaneInfo,
    here: Boolean,
    place: String,
    surfaces: PaneSurfaces,
    onOpen: (() -> Unit)?,
    modifier: Modifier,
) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    val status = statusOf(info)
    val title = paneTitle(info)
    Box(
        modifier
            .shadow(if (here) 10.dp else 3.dp, shape)
            .clip(shape)
            .background(tokens.color.surface2)
            .then(if (onOpen == null) Modifier else Modifier.action("Go to $title", onOpen, shape, selected = here, state = "${statusWord(status)}, $place")),
    ) {
        if (info.paints) {
            Box(Modifier.fillMaxSize().padding(bottom = LABEL).clearAndSetSemantics { }) { surfaces.Miniature(pane, Modifier.fillMaxSize()) }
        } else {
            MapWords(pane, Modifier.fillMaxSize().padding(bottom = LABEL).clearAndSetSemantics { })
        }
        Row(
            Modifier
                .align(Alignment.BottomStart)
                .fillMaxWidth()
                .height(LABEL)
                .background(if (status == AgentStatus.Blocked) tokens.color.blockedBg else tokens.color.bar)
                .padding(horizontal = 9.dp)
                .clearAndSetSemantics { },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            StatusMark(status, 7.dp)
            KText(title, tokens.type.micro, if (here || status == AgentStatus.Blocked) tokens.color.text else tokens.color.dim)
        }
        Box(Modifier.fillMaxSize().edge(if (here) BorderSpec(2.dp, tokens.color.accent) else BorderSpec(1.dp, tokens.color.line), shape))
    }
}

// A pane with no grid of its own is its conversation, and the newest line of it is what a miniature
// can say.
@Composable
private fun MapWords(pane: PaneState, modifier: Modifier) {
    val tokens = Kampr.tokens
    Column(
        modifier.padding(11.dp),
        verticalArrangement = Arrangement.spacedBy(7.dp, Alignment.Bottom),
    ) {
        IconGlyph(KamprIcons.chat, 16.dp, tokens.color.mute)
        KText(pane.lastLine() ?: "Nothing said yet", tokens.type.captionSmall, tokens.color.dim, maxLines = 4)
    }
}
