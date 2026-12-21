package dev.kampr.terminal

import androidx.compose.ui.unit.IntRect
import dev.kampr.terminal.render.Slice
import dev.kampr.terminal.render.pictureSlice
import kotlin.test.Test
import kotlin.test.assertEquals

// docs/32: the picture is fitted into its box keeping its shape and centred, and a run of cells
// shows what of it lies under them. Cells here are 10x20 px and the box is 4x2 cells, 40x40 px.
class PictureSliceTest {
    private fun slice(width: Int, height: Int, row: Int, from: Int, to: Int) = pictureSlice(width, height, boxCols = 4, boxRows = 2, cellWidth = 10f, cellHeight = 20f, boxX = 100f, boxY = 200f, row = row, from = from, to = to)

    @Test
    fun aRunShowsThePartOfTheFittedPictureUnderIt() {
        val cases = listOf(
            // A square picture fills the square box, so each cell is its own quarter-strip.
            Triple(slice(80, 80, row = 0, from = 0, to = 4), "whole top row", Slice(IntRect(0, 0, 80, 40), IntRect(100, 200, 140, 220))),
            Triple(slice(80, 80, row = 1, from = 1, to = 3), "middle of the bottom row", Slice(IntRect(20, 40, 60, 80), IntRect(110, 220, 130, 240))),
            // Twice as wide as tall: 40x20 px centred, so 10 px of empty box above and below.
            Triple(slice(80, 40, row = 0, from = 0, to = 4), "top row of a letterbox", Slice(IntRect(0, 0, 80, 20), IntRect(100, 210, 140, 220))),
            Triple(slice(80, 40, row = 1, from = 0, to = 4), "bottom row of a letterbox", Slice(IntRect(0, 20, 80, 40), IntRect(100, 220, 140, 230))),
            // Twice as tall as wide: 20x40 px centred, so the outer columns are empty.
            Triple(slice(40, 80, row = 0, from = 1, to = 2), "left half", Slice(IntRect(0, 0, 20, 40), IntRect(110, 200, 120, 220))),
        )
        for ((got, what, want) in cases) assertEquals(want, got, what)
    }

    @Test
    fun aRunOutsideThePictureDrawsNothing() {
        assertEquals(null, slice(40, 80, row = 0, from = 0, to = 1))
        assertEquals(null, slice(40, 80, row = 1, from = 3, to = 4))
        assertEquals(null, slice(0, 80, row = 0, from = 0, to = 4))
    }
}
