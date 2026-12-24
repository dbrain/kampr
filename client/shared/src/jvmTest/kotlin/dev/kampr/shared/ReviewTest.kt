package dev.kampr.shared

import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.review.Review
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewKey
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.review.Reviews
import dev.kampr.shared.review.Viewed
import dev.kampr.shared.review.message
import dev.kampr.shared.ui.reviewersOf
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private fun comment(path: String, side: ReviewSide, lines: IntRange, text: String, said: String) = ReviewComment("$path$lines", path, side, lines.first, lines.last, text.lines(), said)

private val MAIN = ReviewKey("N", "/r", "main")

class ReviewTest {
    @Test
    fun aReviewIsTheMessageEveryClientSends() {
        val review = Review(
            listOf(
                comment("src/main.rs", ReviewSide.New, 42..44, "the\n\nlines", "What the comment says.\n"),
                comment("src/lib.rs", ReviewSide.Old, 7..7, "the line", "Two\nlines."),
                comment("Makefile", ReviewSide.Old, 1..2, "````\nx", "Why?"),
            ),
            "An overall note.\n",
        )
        assertEquals(
            """
            Review of fix/it, 3 comments:

            1. Makefile:1-2 (removed lines)
            `````
            ````
            x
            `````
            Why?

            2. src/lib.rs:7 (removed line)
            ```rs
            the line
            ```
            Two
            lines.

            3. src/main.rs:42-44
            ```rs
            the

            lines
            ```
            What the comment says.

            An overall note.
            """.trimIndent(),
            review.message("fix/it"),
        )
        assertEquals("Review of main, 1 comment:\n\n1. a:1\n```\nx\n```\ny", Review(listOf(comment("a", ReviewSide.New, 1..1, "x", "y"))).message("main"))
    }

    @Test
    fun aReviewSurvivesARestartAndIsKeptByBranch() {
        val prefs = MemoryPrefs()
        val first = comment("a", ReviewSide.New, 1..1, "x", "y")
        Reviews(prefs).apply {
            write(MAIN, first)
            write(MAIN, first.copy(said = "z", of = "abc"))
            note(MAIN.copy(branch = "other"), "n")
        }
        val again = Reviews(prefs)
        assertEquals(listOf("z" to "abc"), again.of(MAIN).comments.map { it.said to it.of })
        again.clear(MAIN)
        assertTrue(Reviews(prefs).of(MAIN).isEmpty)
        assertEquals("n", Reviews(prefs).of(MAIN.copy(branch = "other")).note)
    }

    @Test
    fun aTickIsForThePatchThatWasRead() {
        val prefs = MemoryPrefs()
        Viewed(prefs).tick("N", "/r", "a", "+x", true)
        val again = Viewed(prefs)
        assertTrue(again.has("N", "/r", "a", "+x"))
        assertFalse(again.has("N", "/r", "a", "+y"))
        again.tick("N", "/r", "a", "+x", false)
        assertFalse(Viewed(prefs).has("N", "/r", "a", "+x"))
    }

    @Test
    fun theAgentWorkingInTheRepositoryIsOfferedFirst() {
        fun pane(id: String, node: String, cwd: String?, agent: String? = "claude") = PaneInfo(id = id, nodeId = node, cwd = cwd, agent = agent)
        val panes = listOf(
            pane("far", "M", "/r"),
            pane("beside", "N", "/rest"),
            pane("below", "N", "/r/crates"),
            pane("shell", "N", "/r", null),
            pane("there", "N", "/r"),
        )
        val offered = reviewersOf(panes, "N", "/r") { it == "below" }
        assertEquals(listOf("there" to true, "below" to true, "beside" to false, "far" to false), offered.map { it.pane to it.here })
        assertEquals(listOf("below"), offered.filter { it.asking }.map { it.pane })
    }
}
