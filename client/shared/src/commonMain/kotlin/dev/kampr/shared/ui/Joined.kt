package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr

private val LocalJoined = compositionLocalOf { false }

private val SEAM = 1.dp

// Buttons side by side are one control: one outline, and a seam where a gap would be. The seam is
// this row's ground showing between them, so every button inside paints its own.
@Composable
fun Joined(modifier: Modifier = Modifier, radius: Dp = Kampr.tokens.radii.md, content: @Composable RowScope.() -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(radius)
    Row(
        modifier.clip(shape).background(tokens.color.line).edge(tokens.card, shape).group(),
        horizontalArrangement = Arrangement.spacedBy(SEAM),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CompositionLocalProvider(LocalJoined provides true) { content() }
    }
}

@Composable
internal fun joined(): Boolean = LocalJoined.current

@Composable
fun buttonShape(radius: Dp): Shape = if (LocalJoined.current) RectangleShape else RoundedCornerShape(radius)

@Composable
fun Modifier.buttonEdge(shape: Shape): Modifier = if (LocalJoined.current) this else edge(Kampr.tokens.card, shape)
