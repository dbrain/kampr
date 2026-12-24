package dev.kampr.conversation.git

import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.parsePatch
import dev.kampr.shared.net.RepoChange
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewSide
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

private val ROWS = parsePatch("@@ -1,4 +1,5 @@\n a\n-b\n+B\n+C\n d\n e")

private fun line(sign: Char, number: Int) = LineRef(if (sign == '-') ReviewSide.Old else ReviewSide.New, number)

private fun comment(side: ReviewSide, first: Int, vararg lines: String) = ReviewComment("c", "a.rs", side, first, first + lines.size - 1, lines.toList(), "why?")

class GitPiecesTest {
    @Test
    fun changesGroupByWhereGitHoldsThem() {
        fun change(path: String, x: String, y: String, orig: String? = null, conflict: Boolean = false) = RepoChange(path, "/r/$path", x, y, orig, conflict)
        val entries = entriesOf(
            listOf(
                change("a", "M", " "),
                change("b", "M", "M"),
                change("c", " ", "D"),
                change("d", "?", "?"),
                change("e", "U", "U"),
                change("f", "A", "A", conflict = true),
                change("g", "R", " ", orig = "was"),
            ),
        )
        assertEquals(
            mapOf(Area.Conflicted to "ef", Area.Staged to "abg", Area.Unstaged to "bc", Area.Untracked to "d"),
            entries.groupBy { it.area }.mapValues { (_, here) -> here.joinToString("") { it.path } },
        )
        assertEquals(listOf("g", "was"), entries.single { it.path == "g" }.paths)
    }

    @Test
    fun aPickReachesToTheNextLinePressedAndLetsItsOnlyLineGo() {
        val one = null.pressed("x", line('+', 2), null)
        assertNull(one.pressed("x", line('+', 2), null))
        val reached = assertNotNull(one.pressed("x", line('+', 4), null))
        assertEquals(listOf("B", "C", "d"), reached.lines(ROWS).map { it.text })
        assertEquals(line('+', 1), one.pressed("y", line('+', 1), null)?.to, "another file starts over")
        val back = Picked("x", line('+', 4), line('+', 1))
        assertEquals(listOf("a", "b", "B", "C", "d"), back.lines(ROWS).map { it.text })
        assertEquals(listOf("a", "b", "d"), back.copy(half = ReviewSide.Old).lines(ROWS).map { it.text })
        assertEquals(listOf("a", "B", "C", "d"), back.copy(half = ReviewSide.New).lines(ROWS).map { it.text })
        assertEquals(emptyList(), Picked("x", line('+', 40), line('+', 1)).lines(ROWS))
    }

    @Test
    fun aCommentIsOnWhatTheLinesAreNowUnlessTheyAreGone() {
        val all = ROWS.filterIsInstance<PatchRow.Line>()
        val mixed = assertNotNull(commentOn("a.rs", all.subList(1, 4), "c"))
        assertEquals(Triple(ReviewSide.New, 2..3, listOf("B", "C")), Triple(mixed.side, mixed.first..mixed.last, mixed.lines))
        val gone = assertNotNull(commentOn("a.rs", listOf(all[1]), "c"))
        assertEquals(Triple(ReviewSide.Old, 2..2, listOf("b")), Triple(gone.side, gone.first..gone.last, gone.lines))
    }

    @Test
    fun aCommentKnowsWhetherItsLinesAreStillThere() {
        val cases = listOf(
            comment(ReviewSide.New, 2, "B", "C") to Standing.InPlace,
            comment(ReviewSide.New, 2, "B", "c") to Standing.Moved,
            comment(ReviewSide.Old, 2, "b") to Standing.InPlace,
            comment(ReviewSide.New, 90, "z") to Standing.Outside,
            comment(ReviewSide.New, 5, "e", "f") to Standing.Outside,
        )
        for ((comment, standing) in cases) assertEquals(standing, standing(comment, ROWS), "$comment")
    }

    @Test
    fun aCommentStandsUnderItsLastLineAndAMovedOneOverTheFile() {
        val here = comment(ReviewSide.New, 2, "B", "C")
        for (split in listOf(false, true)) {
            val pieces = piecesOf(ROWS, split, listOf(here), null, below = true)
            val at = pieces.indexOf(Piece.Said(here, Standing.InPlace))
            val before = pieces[at - 1]
            val line = if (before is Piece.Two) (before.row as dev.kampr.conversation.diff.SplitRow.Pair).right else (before as Piece.One).row as PatchRow.Line
            assertEquals("C", line?.text, "split $split")
            assertEquals(Piece.Below, pieces.last())
        }
        val moved = comment(ReviewSide.New, 2, "was")
        assertEquals(Piece.Said(moved, Standing.Moved), piecesOf(ROWS, false, listOf(moved), null, below = false).first())
        assertEquals(listOf<Piece>(Piece.Writing(here)), piecesOf(ROWS, false, listOf(here), here, below = false).filter { it is Piece.Said || it is Piece.Writing })
    }

    @Test
    fun aCommitsWholeMessageComesOutOfWhatGitShows() {
        val shown = "commit abc\nAuthor:     D\nCommitDate: x\n\n    Subject\n\n    Body\n      indented\n---\n a | 1 +\n\ndiff --git a/a b/a\n"
        assertEquals("Subject\n\nBody\n  indented", messageOf(shown))
    }
}
