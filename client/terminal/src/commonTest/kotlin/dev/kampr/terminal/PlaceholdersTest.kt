package dev.kampr.terminal

import dev.kampr.shared.model.appendGlyph
import dev.kampr.terminal.render.Placeholders
import dev.kampr.terminal.render.Placeholders.BASE
import dev.kampr.terminal.render.Slot
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

// The id a picture is named by and the foreground that carries it, as `kampr_core::placeholder::ink`.
internal fun ink(image: Int): Triple<Int, Int, Int> = Triple(image ushr 16 and 0xFF, image ushr 8 and 0xFF, image and 0xFF)

internal fun marks(image: Int, row: Int, col: Int): String {
    val out = StringBuilder().appendGlyph(Placeholders.DIACRITICS[row]).appendGlyph(Placeholders.DIACRITICS[col])
    val high = image ushr 24
    if (high > 0) out.appendGlyph(Placeholders.DIACRITICS[high])
    return out.toString()
}

// A port of `kampr_core::placeholder`'s own cases: the node and every client read a cell alike.
class PlaceholdersTest {
    @Test
    fun readsWhatClaudeCodeDraws() {
        val (r, g, b) = ink(7_763_368)
        assertEquals(Triple(118, 117, 168), Triple(r, g, b))
        val fg = Placeholders.rgbId(r, g, b)
        for ((row, col) in listOf(0 to 0, 0 to 16, 7 to 3, 296 to 296)) {
            assertEquals(Slot(fg, row, col), Placeholders.read(BASE, marks(fg, row, col), fg, null))
        }
        assertEquals("\u0305\u030d", marks(7_763_368, 0, 1))
    }

    @Test
    fun aMissingMarkContinuesTheCellToItsLeft() {
        val left = Slot(5, 2, 3)
        val rowOnly = StringBuilder().appendGlyph(Placeholders.DIACRITICS[2]).toString()
        val cases = listOf(
            Triple("", left, Slot(5, 2, 4)),
            Triple(rowOnly, left, Slot(5, 2, 4)),
            Triple("", left.copy(image = 6), Slot(5, 0, 0)),
            Triple(rowOnly, null, Slot(5, 2, 0)),
        )
        for ((worn, after, want) in cases) {
            assertEquals(want, Placeholders.read(BASE, worn, 5, after), "${worn.length} marks after $after")
        }
        assertNull(Placeholders.read('x'.code, "", 5, null))
    }

    @Test
    fun aThirdMarkIsTheIdsTopByte() {
        val image = 0x0301_0203
        val (r, g, b) = ink(image)
        assertEquals(Slot(image, 1, 2), Placeholders.read(BASE, marks(image, 1, 2), Placeholders.rgbId(r, g, b), null))
    }

    @Test
    fun theTableIsKittysWholeTable() {
        assertEquals(297, Placeholders.DIACRITICS.size)
        assertEquals(0x305, Placeholders.DIACRITICS.first())
        assertEquals(0x1D244, Placeholders.DIACRITICS.last())
        assertEquals(Placeholders.DIACRITICS.sorted(), Placeholders.DIACRITICS.toList(), "a binary search needs it sorted")
    }
}
