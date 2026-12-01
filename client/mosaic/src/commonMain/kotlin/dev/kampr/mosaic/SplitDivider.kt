package dev.kampr.mosaic

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.TILE_WHOLE
import dev.kampr.shared.model.TileDivider
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import kotlin.math.abs
import kotlin.math.roundToInt

// Wide enough to grab and mostly over the lower cell's header, so a stacked cell's last row, or the
// key row standing on it, keeps its own presses.
internal val HIT_BEFORE = 5.dp
internal val HIT_AFTER = 13.dp

private val KEY_STEP = 24.dp
private val GRIP = 40.dp
private val GLOW = 11.dp
private const val FADE_MS = 140

@Composable
internal fun SplitDivider(
    split: TileNode.Split,
    placed: () -> TileDivider?,
    origin: () -> LayoutCoordinates?,
    title: (String) -> String,
    onMoving: (Boolean) -> Unit,
    onRatio: (Int?) -> Unit,
) {
    val tokens = Kampr.tokens
    val density = LocalDensity.current
    val source = remember { MutableInteractionSource() }
    val hovered by source.collectIsHoveredAsState()
    var focused by remember { mutableStateOf(false) }
    var dragging by remember { mutableStateOf(false) }
    val self = remember { arrayOfNulls<LayoutCoordinates>(1) }
    val at by rememberUpdatedState(placed)
    val choose by rememberUpdatedState(onRatio)
    val move by rememberUpdatedState(onMoving)
    val down = split.down

    val fade = if (LocalReduceMotion.current) snap<Float>() else tween(FADE_MS)
    val lit by animateFloatAsState(if (hovered || focused || dragging) 1f else 0f, fade)
    val grabbed by animateFloatAsState(if (dragging) 1f else 0f, fade)

    fun nudge(by: Dp) {
        placed()?.let { onRatio(it.moved(with(density) { by.toPx() })) }
    }

    Box(
        Modifier
            .fillMaxSize()
            .onPlaced { self[0] = it }
            .pointerHoverIcon(remember(down) { resizeCursor(across = !down) }, overrideDescendants = true)
            .hoverable(source)
            .semantics(mergeDescendants = true) {
                val now = placed() ?: return@semantics
                val share = (now.ratio / 10f).roundToInt()
                contentDescription = "Resize ${named(now.before, title)} and ${named(now.after, title)}"
                stateDescription = "$share percent ${if (down) "above" else "left"}, ${100 - share} percent ${if (down) "below" else "right"}"
                progressBarRangeInfo = ProgressBarRangeInfo(now.ratio / 10f, now.low / 10f..now.high / 10f)
                setProgress { want ->
                    val next = (want * 10).roundToInt().coerceIn(now.low, now.high)
                    if (next != now.ratio) onRatio(next)
                    next != now.ratio
                }
                customActions = listOf(
                    CustomAccessibilityAction("Reset this divider") {
                        onRatio(null)
                        true
                    },
                )
            }
            .onFocusChanged { focused = it.isFocused }
            .focusable()
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                when (event.key) {
                    if (down) Key.DirectionUp else Key.DirectionLeft -> nudge(-KEY_STEP)
                    if (down) Key.DirectionDown else Key.DirectionRight -> nudge(KEY_STEP)
                    Key.Enter -> onRatio(null)
                    else -> return@onPreviewKeyEvent false
                }
                true
            }
            .pointerInput(down) {
                // The divider moves under the finger, so a drag is measured in the layout it moves
                // through rather than in its own box.
                fun along(local: Offset): Float? {
                    val mine = self[0]?.takeIf { it.isAttached } ?: return null
                    val whole = origin()?.takeIf { it.isAttached } ?: return null
                    return whole.localPositionOf(mine, local).let { if (down) it.y else it.x }
                }
                var tapped = Long.MIN_VALUE / 2
                awaitEachGesture {
                    val press = awaitFirstDown()
                    press.consume()
                    val from = along(press.position) ?: return@awaitEachGesture
                    val grab = from - (at()?.at ?: return@awaitEachGesture)
                    val slop = if (press.type == PointerType.Mouse) 1f else viewConfiguration.touchSlop / 2
                    var still = true
                    try {
                        while (true) {
                            val change = awaitPointerEvent().changes.firstOrNull { it.id == press.id } ?: break
                            val here = along(change.position) ?: break
                            if (still && abs(here - from) > slop) {
                                still = false
                                dragging = true
                            }
                            change.consume()
                            if (!still) {
                                move(true)
                                at()?.ratioAt(here - grab)?.let { choose(it) }
                            }
                            if (!change.pressed) break
                        }
                    } finally {
                        dragging = false
                        if (!still) move(false)
                    }
                    if (still) {
                        val again = press.uptimeMillis - tapped < viewConfiguration.doubleTapTimeoutMillis
                        tapped = if (again) Long.MIN_VALUE / 2 else press.uptimeMillis
                        if (again) choose(null)
                    }
                }
            }
            .drawBehind { paintDivider(down, lit, grabbed, tokens.color.mute, tokens.color.accent, tokens.color.bar) },
    ) {
        if (dragging) {
            placed()?.let { now ->
                val share = (now.ratio * 100f / TILE_WHOLE).roundToInt()
                Readout("$share · ${100 - share}", down)
            }
        }
    }
}

private fun named(panes: List<String>, title: (String) -> String): String = panes.joinToString(", ") { title(it) }

private fun DrawScope.centre(down: Boolean): Float = if (down) (HIT_BEFORE + GAP / 2).toPx() else size.width / 2

private fun DrawScope.strip(down: Boolean, middle: Float, thick: Float, long: Float, colour: Color) {
    val length = if (down) size.width else size.height
    val start = (length - long) / 2
    val round = CornerRadius(thick / 2)
    if (down) {
        drawRoundRect(colour, Offset(start, middle - thick / 2), Size(long, thick), round)
    } else {
        drawRoundRect(colour, Offset(middle - thick / 2, start), Size(thick, long), round)
    }
}

private fun DrawScope.paintDivider(down: Boolean, lit: Float, grabbed: Float, idle: Color, accent: Color, halo: Color) {
    val length = if (down) size.width else size.height
    val middle = centre(down)
    if (grabbed > 0f) {
        val reach = GLOW.toPx()
        val clear = accent.copy(alpha = 0f)
        val glow = listOf(clear, accent.copy(alpha = 0.32f * grabbed), clear)
        val brush = if (down) Brush.verticalGradient(glow, middle - reach, middle + reach) else Brush.horizontalGradient(glow, middle - reach, middle + reach)
        if (down) {
            drawRect(brush, Offset(0f, middle - reach), Size(length, reach * 2))
        } else {
            drawRect(brush, Offset(middle - reach, 0f), Size(reach * 2, length))
        }
    }
    if (lit > 0f) strip(down, middle, (1.dp + 1.dp * lit).toPx(), length, accent.copy(alpha = accent.alpha * lit))
    val grip = minOf(GRIP.toPx(), length / 3) * (0.7f + 0.3f * lit + 0.2f * grabbed)
    val thick = (4.dp + 2.dp * lit).toPx()
    val rim = 2.dp.toPx()
    strip(down, middle, thick + rim * 2, grip + rim * 2, halo)
    strip(down, middle, thick, grip, lerp(idle.copy(alpha = idle.alpha * 0.8f), accent, lit))
}

@Composable
private fun Readout(text: String, down: Boolean) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.pill)
    Box(Modifier.fillMaxSize().wrapContentSize(Alignment.Center, unbounded = true)) {
        Box(
            Modifier
                .offset(x = if (down) 64.dp else 0.dp, y = if (down) (HIT_BEFORE - HIT_AFTER) / 2 else 46.dp)
                .shadow(6.dp, shape)
                .background(tokens.color.accent, shape)
                .padding(horizontal = 9.dp, vertical = 4.dp),
        ) { KText(text, tokens.type.metaSmall, tokens.color.onAccent) }
    }
}
