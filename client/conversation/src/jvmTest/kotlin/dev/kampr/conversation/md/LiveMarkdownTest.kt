package dev.kampr.conversation.md

import dev.kampr.conversation.ShownReply
import kotlin.test.Test
import kotlin.test.assertEquals

private fun inked(source: String): Set<String> = liveMarkdown(source).inks.filter { it.ink != Ink.Marker }.mapTo(HashSet()) { "${it.ink} ${source.substring(it.from, it.to)}" }

class LiveMarkdownTest {
    @Test
    fun markdownIsInkedWhereItWillRenderAndNowhereElse() {
        for ((source, want) in listOf(
            "a **bold** word" to setOf("Bold bold"),
            "an *italic* and _another_" to setOf("Italic italic", "Italic another"),
            "**bold and *both* here**" to setOf("Bold bold and *both* here", "Italic both"),
            "~~gone~~" to setOf("Strike gone"),
            "run `make **check**` now" to setOf("Code `make **check**`"),
            "# Title" to setOf("Heading # Title"),
            "> **said**" to setOf("Bold said"),
            "- *item*" to setOf("Italic item"),
            "```\nlet **x**\n```\n**y**" to setOf("Code ```", "Code let **x**", "Bold y"),
            "kampr_core and SC_4_H5" to emptySet(),
            "2 * 3 * 4" to emptySet(),
            "**not closed" to emptySet(),
            "\\*not this\\*" to emptySet(),
            "#hashtag and --flag -x" to emptySet(),
            "****" to emptySet(),
            "`" to emptySet(),
        )) {
            assertEquals(want, inked(source), source)
        }
    }

    @Test
    fun aQuotesMarkerIsOutOfSightAndAnyOtherAngleIsNot() {
        for ((source, want) in listOf(
            "> hi" to "hi",
            "one\n> two\nthree" to "one\ntwo\nthree",
            "> > deep" to "deep",
            "> " to " ",
            ">" to ">",
            ">hi" to ">hi",
            "a > b" to "a > b",
            "```\n> x\n```" to "```\n> x\n```",
            "- a\n* b" to "• a\n• b",
        )) {
            val shown = ShownReply(source, emptyList())
            assertEquals(want, shown.swaps.asReversed().fold(source) { text, swap -> text.replaceRange(swap.from, swap.to, swap.shown) }, source)
        }
        assertEquals(listOf(0, 0, 0, 1, 2), (0..4).map(ShownReply("> hi", emptyList())::shownAt))
    }

    private data class Typed(val name: String, val before: String, val after: String, val caret: Int, val want: Pair<String, Int>?)

    @Test
    fun aQuoteIsOneThingToWhoeverIsTyping() {
        for (edit in listOf(
            Typed("backspace at its front", "> hi", ">hi", 1, "hi" to 0),
            Typed("backspace in an empty one", "> ", ">", 1, "" to 0),
            Typed("backspace at its front, the caret before the hidden marker", "a\n> hi", "a> hi", 1, "a\nhi" to 2),
            Typed("backspace at its front, two deep", "> > hi", "> >hi", 3, "hi" to 0),
            Typed("backspace among its words", "> hi", "> h", 3, null),
            Typed("a new line at its end", "> hi", "> hi\n", 5, "> hi\n> " to 7),
            Typed("a new line in its middle", "> hithere", "> hi\nthere", 5, "> hi\n> there" to 7),
            Typed("a new line in an empty one", "> hi\n> ", "> hi\n> \n", 8, "> hi\n" to 5),
            Typed("words typed before the hidden marker", "> hi", "a> hi", 1, "> ahi" to 3),
            Typed("the first letter deleted with the hidden marker", "> hi", "i", 0, "> i" to 2),
            Typed("the only letter deleted with the hidden marker", "> h", "", 0, "> " to 2),
            Typed("a letter typed over the hidden marker", "> hi", "ahi", 1, "> ahi" to 3),
            Typed("the whole line deleted", "> hi", "", 0, null),
            Typed("everything typed over", "> hi", "x", 1, null),
            Typed("a new line at its front", "> hi", "\nhi", 1, "\n> hi" to 1),
            Typed("words typed inside", "> hi", "> hix", 5, null),
            Typed("a new line elsewhere", "hi", "hi\n", 3, null),
            Typed("a quote being started", ">", "> ", 2, null),
        )) {
            assertEquals(edit.want, quoteKept(edit.before, edit.after, edit.caret), edit.name)
        }
    }
}
