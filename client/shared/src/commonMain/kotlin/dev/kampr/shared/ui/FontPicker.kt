package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr

private val GAP = 8.dp

internal class FontSample(val text: AnnotatedString, val style: TextStyle, val ground: Color)

// The sample is drawn in the chosen face only: showing every face at once would fetch fonts nobody
// picked, and a terminal's is four files of a megabyte each.
@Composable
internal fun <T> FontPicker(
    what: String,
    fonts: List<T>,
    chosen: T,
    titleOf: (T) -> String,
    sample: FontSample,
    modifier: Modifier = Modifier,
    onPick: (T) -> Unit,
) {
    val tokens = Kampr.tokens
    Column(modifier, verticalArrangement = Arrangement.spacedBy(GAP)) {
        LabelText("${what.replaceFirstChar(Char::uppercaseChar)} font on this device", tokens.type.sectionLabel, tokens.color.mute)
        BoxWithConstraints {
            val titles = fonts.map(titleOf)
            val columns = columnPlan(maxWidth, GAP, fonts.size, min = widest(titles) + 24.dp).count
            val lead = fonts.size % columns
            val rows = listOf(fonts.take(lead)).filter { it.isNotEmpty() } + fonts.drop(lead).chunked(columns)
            Column(verticalArrangement = Arrangement.spacedBy(GAP)) {
                for (row in rows) {
                    Row(horizontalArrangement = Arrangement.spacedBy(GAP)) {
                        for (font in row) {
                            Choice(titleOf(font), "${titleOf(font)} $what font", font == chosen, Modifier.weight(1f)) { onPick(font) }
                        }
                    }
                }
            }
        }
        val shape = RoundedCornerShape(tokens.radii.md)
        BasicText(
            sample.text,
            Modifier
                .fillMaxWidth()
                .clip(shape)
                .background(sample.ground)
                .edge(tokens.card, shape)
                .padding(horizontal = 12.dp, vertical = 10.dp)
                .named("A sample of the $what in ${titleOf(chosen)}"),
            style = sample.style,
            softWrap = false,
        )
    }
}

@Composable
private fun widest(titles: List<String>): Dp {
    val tokens = Kampr.tokens
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    return remember(titles, tokens, measurer, density) {
        val drawn = titles.map { if (tokens.label.uppercase) it.uppercase() else it }
        with(density) { drawn.maxOf { measurer.measure(it, tokens.type.buttonSmall, maxLines = 1).size.width }.toDp() }
    }
}
