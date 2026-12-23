package dev.kampr.conversation

import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import dev.kampr.conversation.md.Ink
import dev.kampr.conversation.md.Inked
import dev.kampr.conversation.md.liveMarkdown
import dev.kampr.shared.theme.Kampr

private const val CHIP_GROUND = 0.16f

// A quote with no words yet: a keyboard sends no backspace to a box that shows it nothing to delete.
private const val EMPTY_QUOTE = " "
private val BAR = 2.dp
private val BAR_OUT = 10.dp

private val OWN = Regex("""\[(image|file) (\d+): .*]""")

// What a tile wears and the words show for it, so the two are seen to be one file: the pane's own
// `[Image #1]` as it is, and this box's `[image 1: shot.png]` in the same shape.
internal fun tagOf(label: String): String = OWN.matchEntire(label)?.let { "${it.groupValues[1].replaceFirstChar(Char::uppercase)} #${it.groupValues[2]}" } ?: label.removeSurrounding("[", "]")

// What the reply box shows for what it holds. The words themselves stay as typed, because they are
// the pane's own line as well: a quote's `> ` is taken out of sight for the bar beside it, a file's
// label is its tile's tag, and everything else is only coloured.
internal class ShownReply(source: String, labels: List<String>) {
    class Swap(val from: Int, val to: Int, val shown: String, val chip: Boolean = false)

    private class Quoted(val from: Int, val to: Int)

    val swaps: List<Swap>
    val inks: List<Inked>
    private val quotes: List<Quoted>

    init {
        val chips = labels.distinct()
            .flatMap { label -> Regex.escape(label).toRegex().findAll(source).map { Swap(it.range.first, it.range.last + 1, "[${tagOf(label)}]", chip = true) } }
            .sortedBy { it.from }
        // A file's name is not markdown, whatever is in it.
        val words = StringBuilder(source)
        for (chip in chips) for (at in chip.from until chip.to) words[at] = 'x'
        val live = liveMarkdown(words.toString())
        inks = live.inks
        swaps = (chips + live.quotes.map { Swap(it.from, it.text, if (it.text == it.to) EMPTY_QUOTE else "") } + live.bullets.map { Swap(it, it + 1, "•") }).sortedBy { it.from }
        quotes = live.quotes.map { Quoted(shownAt(it.text), shownAt(it.to)) }
    }

    fun shownAt(at: Int): Int {
        var shift = 0
        for (swap in swaps) {
            if (swap.from >= at) break
            if (at < swap.to) return swap.from + shift + swap.shown.length
            shift += swap.shown.length - (swap.to - swap.from)
        }
        return at + shift
    }

    // The top and bottom of each line of a quote, wrapped rows and all, in `layout`'s own pixels.
    fun bars(layout: TextLayoutResult): List<Pair<Float, Float>> {
        val end = layout.layoutInput.text.length
        return quotes.filter { it.to <= end }.map {
            layout.getLineTop(layout.getLineForOffset(it.from)) to layout.getLineBottom(layout.getLineForOffset(it.to))
        }
    }
}

internal class ReplyInk(private val labels: List<String>, private val chip: SpanStyle, private val styles: Map<Ink, SpanStyle>) : OutputTransformation {
    override fun TextFieldBuffer.transformOutput() {
        val shown = ShownReply(asCharSequence().toString(), labels)
        for (swap in shown.swaps.asReversed()) replace(swap.from, swap.to, swap.shown)
        for (ink in shown.inks) {
            val from = shown.shownAt(ink.from)
            val to = shown.shownAt(ink.to)
            if (to > from) addStyle(styles.getValue(ink.ink), from, to)
        }
        for (swap in shown.swaps) if (swap.chip) shown.shownAt(swap.from).let { addStyle(chip, it, it + swap.shown.length) }
    }
}

@Composable
internal fun rememberReplyInk(labels: List<String>): ReplyInk {
    val tokens = Kampr.tokens
    val palette = rememberConversationPalette()
    val code = rememberInlineStyles(palette).code
    return remember(labels, tokens, code) {
        ReplyInk(
            labels,
            SpanStyle(color = tokens.color.accent, background = tokens.color.accent.copy(alpha = CHIP_GROUND)),
            mapOf(
                Ink.Bold to SpanStyle(fontWeight = FontWeight.Bold),
                Ink.Italic to SpanStyle(fontStyle = FontStyle.Italic),
                Ink.Strike to SpanStyle(textDecoration = TextDecoration.LineThrough),
                Ink.Code to code,
                Ink.Heading to SpanStyle(fontWeight = FontWeight.W800, fontSize = 1.13.em),
                Ink.Marker to SpanStyle(color = tokens.color.mute),
            ),
        )
    }
}

// Drawn in the room the field already keeps at its side, so a wrapped row starts level with the
// first one, and cut to the field, which scrolls its words under its own edges.
internal fun Modifier.quoteBars(shown: ShownReply, layout: () -> TextLayoutResult?, scrolled: () -> Int, color: Color): Modifier = drawBehind {
    val bars = layout()?.let(shown::bars).orEmpty()
    if (bars.isEmpty()) return@drawBehind
    clipRect(left = -BAR_OUT.toPx()) {
        for ((top, bottom) in bars) {
            drawRect(color, Offset(-BAR_OUT.toPx(), top - scrolled()), Size(BAR.toPx(), bottom - top))
        }
    }
}
