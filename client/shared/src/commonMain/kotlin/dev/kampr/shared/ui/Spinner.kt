package dev.kampr.shared.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import kotlinx.coroutines.delay

@Composable
fun Spinner(label: String, size: Dp = 22.dp, modifier: Modifier = Modifier) = SpinnerRing(Kampr.tokens.color.mute, size, modifier.announce(label))

private const val STEPS = 12
private const val TURN_MS = 900L

// Turns whatever `LocalReduceMotion` says: the turning is the whole of what it says, and stood
// still it reads as hung. It turns in steps because it stays up for as long as an agent works, and
// a frame at the display's rate repaints the whole scene on the web (a browser core at 80%).
@Composable
fun SpinnerRing(tint: Color, size: Dp, modifier: Modifier = Modifier, stroke: Dp = 2.dp) {
    var step by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(TURN_MS / STEPS)
            step = (step + 1) % STEPS
        }
    }
    Canvas(modifier.size(size)) {
        val width = stroke.toPx()
        drawArc(tint.copy(alpha = 0.25f), 0f, 360f, false, style = Stroke(width))
        drawArc(tint, step * 360f / STEPS, 90f, false, style = Stroke(width, cap = StrokeCap.Round))
    }
}

// A state said in its own colour, small enough to sit beside a title.
@Composable
fun StateChip(text: String, tone: Color, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(Kampr.tokens.radii.pill)
    Box(modifier.background(tone.copy(alpha = 0.16f), shape).padding(horizontal = 8.dp, vertical = 2.dp)) {
        DisableSelection { KText(text, Kampr.tokens.type.badge, tone) }
    }
}
