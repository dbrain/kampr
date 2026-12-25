package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprTokens

private val LocalJoined = compositionLocalOf { false }

private val SEAM = 1.dp

// Buttons side by side are one control: one outline, and a seam where a gap would be. The seam is
// this row's ground showing between them, so every button inside paints its own.
@Composable
fun Joined(modifier: Modifier = Modifier, radius: Dp = Kampr.tokens.radii.md, content: @Composable RowScope.() -> Unit) {
    Row(
        modifier.block(radius),
        horizontalArrangement = Arrangement.spacedBy(SEAM),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CompositionLocalProvider(LocalJoined provides true) { content() }
    }
}

@Composable
fun JoinedColumn(modifier: Modifier = Modifier, radius: Dp = Kampr.tokens.radii.md, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.block(radius), verticalArrangement = Arrangement.spacedBy(SEAM), horizontalAlignment = Alignment.CenterHorizontally) {
        CompositionLocalProvider(LocalJoined provides true) { content() }
    }
}

// Buttons that may not fit on one line, still as one control: they share the lines out evenly and
// each line is filled, because a short one would leave a hole in the outline.
@Composable
fun JoinedFlow(modifier: Modifier = Modifier, radius: Dp = Kampr.tokens.radii.md, content: @Composable () -> Unit) {
    Layout({ CompositionLocalProvider(LocalJoined provides true, content = content) }, modifier.block(radius)) { measurables, constraints ->
        val seam = SEAM.roundToPx()
        val room = constraints.maxWidth
        val wanted = measurables.map { it.maxIntrinsicWidth(Constraints.Infinity).coerceAtMost(room) }
        val lines = shareLines(wanted, seam, room)
        val width = if (lines.size == 1) lines[0].sumOf { wanted[it] } + seam * (lines[0].size - 1) else room
        val placed = lines.map { line ->
            val spare = width - line.sumOf { wanted[it] } - seam * (line.size - 1)
            val widths = line.mapIndexed { at, index -> wanted[index] + spare / line.size + if (at < spare % line.size) 1 else 0 }
            val height = line.indices.maxOf { measurables[line[it]].minIntrinsicHeight(widths[it]) }
            line.indices.map { measurables[line[it]].measure(Constraints.fixed(widths[it], height)) }
        }
        val height = placed.sumOf { it[0].height } + seam * (placed.size - 1).coerceAtLeast(0)
        layout(width.coerceAtLeast(constraints.minWidth), height.coerceAtLeast(constraints.minHeight)) {
            var y = 0
            for (line in placed) {
                var x = 0
                for (button in line) {
                    button.placeRelative(x, y)
                    x += button.width + seam
                }
                y += line[0].height + seam
            }
        }
    }
}

// The fewest lines that hold them all, then the narrowest line length that still takes no more.
internal fun shareLines(widths: List<Int>, seam: Int, room: Int): List<List<Int>> {
    fun pack(limit: Int): List<List<Int>> = buildList {
        var line = mutableListOf<Int>()
        var used = 0
        widths.forEachIndexed { index, width ->
            if (line.isNotEmpty() && used + seam + width > limit) {
                add(line)
                line = mutableListOf()
                used = 0
            }
            used += width + if (line.isEmpty()) 0 else seam
            line += index
        }
        if (line.isNotEmpty()) add(line)
    }
    val fewest = pack(room)
    var low = widths.maxOrNull() ?: 0
    var high = room
    while (low < high) {
        val middle = (low + high) / 2
        if (pack(middle).size <= fewest.size) high = middle else low = middle + 1
    }
    return pack(high)
}

@Composable
private fun Modifier.block(radius: Dp): Modifier {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(radius)
    return clip(shape).background(tokens.color.line).edge(tokens.card, shape).group()
}

@Composable
internal fun joined(): Boolean = LocalJoined.current

@Composable
fun buttonShape(radius: Dp): Shape = if (LocalJoined.current) RectangleShape else RoundedCornerShape(radius)

@Composable
fun Modifier.buttonEdge(shape: Shape): Modifier = if (LocalJoined.current) this else edge(Kampr.tokens.card, shape)

// What is picked has to look it on every ground: a light theme's `raise` is darker than the cells
// beside it, which leaves those looking picked, and in some dark ones the two are all but the same.
fun KamprTokens.picked(on: Boolean): Color = when {
    !on -> color.surface
    color.raise.luminance() + 0.05f > 1.1f * (color.surface.luminance() + 0.05f) -> color.raise
    else -> color.accent.copy(alpha = 0.18f).compositeOver(color.surface)
}

// One of a few pages of the same thing, as the list's own Sessions and Machines are.
@Composable
internal fun JoinedTabs(options: List<String>, selected: Int, onSelect: (Int) -> Unit, modifier: Modifier = Modifier, what: String = "view") {
    val tokens = Kampr.tokens
    Joined(modifier) {
        options.forEachIndexed { index, option ->
            val active = index == selected
            Box(
                Modifier
                    .weight(1f)
                    .background(tokens.picked(active))
                    .touchable(LANDSCAPE_TOUCH)
                    .action("$option $what", { onSelect(index) }, RectangleShape, role = Role.Tab, selected = active)
                    .padding(vertical = 8.dp),
                contentAlignment = Alignment.Center,
            ) {
                DisableSelection { KText(option, tokens.type.buttonSmall, if (active) tokens.color.text else tokens.color.dim) }
            }
        }
    }
}
