package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer

// `text` itself where all of it is drawn in `room` pixels, and nothing until the room is known. Cut
// here because Skia, which draws the browser's text, cuts `MiddleEllipsis` at the end.
@Composable
fun elidedMiddle(text: String, style: TextStyle, room: Int): String {
    val measurer = rememberTextMeasurer()
    val whole = glyphFallback(text, style) ?: AnnotatedString(text)
    return remember(whole, style, room) {
        fun fits(said: AnnotatedString) = measurer.measure(said, style, softWrap = false, maxLines = 1).size.width <= room
        fun cut(keep: Int) = text.take((keep + 1) / 2) + "…" + text.takeLast(keep / 2)
        when {
            room == 0 -> ""

            fits(whole) -> text

            else -> {
                var keep = 0
                var over = text.length
                while (over - keep > 1) {
                    val middle = (keep + over) / 2
                    if (fits(AnnotatedString(cut(middle)))) keep = middle else over = middle
                }
                cut(keep)
            }
        }
    }
}
