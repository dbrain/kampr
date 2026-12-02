package dev.kampr.conversation

import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.ui.text.SpanStyle

private val OWN = Regex("""\[(image|file) (\d+): .*]""")

// What a tile wears and the words show for it, so the two are seen to be one file: the pane's own
// `[Image #1]` as it is, and this box's `[image 1: shot.png]` in the same shape.
internal fun tagOf(label: String): String = OWN.matchEntire(label)?.let { "${it.groupValues[1].replaceFirstChar(Char::uppercase)} #${it.groupValues[2]}" } ?: label.removeSurrounding("[", "]")

internal class LabelChips(private val labels: List<String>, private val ink: SpanStyle) : OutputTransformation {
    override fun TextFieldBuffer.transformOutput() {
        var shift = 0
        for ((range, label) in found(asCharSequence())) {
            val shown = "[${tagOf(label)}]"
            val at = range.first + shift
            replace(at, range.last + 1 + shift, shown)
            addStyle(ink, at, at + shown.length)
            shift += shown.length - (range.last + 1 - range.first)
        }
    }

    private fun found(text: CharSequence): List<Pair<IntRange, String>> = labels.distinct()
        .flatMap { label -> Regex.escape(label).toRegex().findAll(text).map { it.range to label }.toList() }
        .sortedBy { it.first.first }
}
