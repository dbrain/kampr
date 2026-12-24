package dev.kampr.terminal

import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.model.appendGlyph
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.terminal.render.GridPoint
import dev.kampr.terminal.render.LogicalText
import dev.kampr.terminal.render.Placeholders
import dev.kampr.terminal.render.Selection
import dev.kampr.terminal.render.SurfaceRows
import dev.kampr.terminal.render.detectTarget
import dev.kampr.terminal.render.selectionsAt
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse

private const val COLS = 20

private fun picture(cells: Int, row: Int): Run {
    val base = buildString { repeat(cells) { appendGlyph(Placeholders.BASE) } }
    val marks = (0 until cells).map {
        buildString {
            appendGlyph(Placeholders.DIACRITICS[row])
            appendGlyph(Placeholders.DIACRITICS[it])
        }
    }
    return Run(0, base, m = marks)
}

private fun row(index: Int, vararg runs: Run) = RowDiff(index, runs.toList())

// Two live rows and two history rows above them, every one carrying a picture beside its text.
private fun paneWithPictures(): SurfaceRows {
    val pane = PaneState("n/w1:p1", StyleTable())
    pane.applyReset(
        ServerMsg.GridReset(
            pane = pane.id,
            cols = COLS,
            rows = 2,
            rowsData = listOf(
                row(0, Run(0, "ab"), picture(3, 0), Run(0, "cd")),
                row(1, Run(0, "ef"), picture(3, 1)),
            ),
            cursor = Cursor(0, 0, true),
            links = emptyList(),
        ),
    )
    pane.applyScrollback(
        ServerMsg.Scrollback(
            pane = pane.id,
            fromTop = 0,
            rows = listOf(
                row(0, Run(0, "old"), picture(2, 0), Run(0, "line")),
                row(1, Run(0, "x"), picture(COLS - 1, 1)),
            ),
            totalRows = 2,
            complete = true,
            capped = false,
        ),
    )
    return SurfaceRows(pane)
}

private fun privateUse(text: String) = text.any { it.isSurrogate() || it.code in 0x300..0x36F }

// docs/32: a picture arrives as cells of U+10EEEE wearing row and column marks. What a person
// copies is text, so each such cell is a space and its marks are gone.
class PlaceholderTextTest {
    private val rows = paneWithPictures()
    private val logical = LogicalText(rows)
    private val live = rows.historyRows

    @Test
    fun copyingAcrossAPictureGivesASpacePerCell() {
        assertEquals("ab   cd", logical.copy(Selection(GridPoint(live, 0), GridPoint(live, COLS - 1))))
    }

    @Test
    fun aPictureAtTheEndOfARowIsTrimmedLikeAnyTrailingBlank() {
        assertEquals("ef", logical.copy(Selection(GridPoint(live + 1, 0), GridPoint(live + 1, COLS - 1))))
        assertEquals("ef", logical.rowAt(live + 1))
    }

    @Test
    fun copyingScrollbackDropsThePictureToo() {
        val text = logical.copy(Selection(GridPoint(0, 0), GridPoint(live + 1, COLS - 1)))
        assertEquals("old  line\nx\nab   cd\nef", text)
        assertFalse(privateUse(text), "the clipboard got placeholder code points: ${text.map { it.code }}")
    }

    @Test
    fun reviewReadsThePictureAsSpaces() {
        assertEquals("old  line", logical.rowAt(0))
        assertEquals("ab   cd", logical.rowAt(live))
    }

    @Test
    fun linkDetectionNeitherSeesThePictureNorLosesItsOffset() {
        val (line, offset) = logical.lineAt(live, 5)
        assertEquals("ab   cd", line)
        assertEquals(5, offset)
        val span = logical.spanOf(live, 5..6)
        assertEquals(Selection(GridPoint(live, 5), GridPoint(live, 6)), span)
        assertEquals(null, detectTarget(line, 2))
    }

    @Test
    fun aDoubleClickOnAPictureSelectsOnlyThatCell() {
        assertEquals(Selection(GridPoint(live, 3), GridPoint(live, 3)), selectionsAt(logical, GridPoint(live, 3), false).here)
        assertEquals(Selection(GridPoint(live, 0), GridPoint(live, 1)), selectionsAt(logical, GridPoint(live, 1), false).here)
    }
}
