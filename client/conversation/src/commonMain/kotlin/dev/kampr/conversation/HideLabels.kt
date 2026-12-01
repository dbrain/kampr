package dev.kampr.conversation

import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer

// Not nothing at all: a place of its own in the line is what lets the caret stand either side of a
// tile and one backspace take it.
internal const val HELD_PLACE = "\u200B"

// The text keeps each label where the file goes; the box draws its tile instead. The space the box
// put after its own label goes with it, so a tile leaves no gap in the words.
internal class HideLabels(private val labels: List<String>) : OutputTransformation {
    override fun TextFieldBuffer.transformOutput() {
        for (range in ranges(asCharSequence()).asReversed()) replace(range.first, range.last + 1, HELD_PLACE)
    }

    fun shown(text: CharSequence): String = ranges(text).asReversed().fold(text.toString()) { left, range -> left.removeRange(range) }

    private fun ranges(text: CharSequence): List<IntRange> = labels.distinct().flatMap { label ->
        val own = if (label.startsWith("[Image #")) "" else " ?"
        Regex(Regex.escape(label) + own).findAll(text).map { it.range }.toList()
    }.sortedBy { it.first }
}
