package dev.kampr.shared

import dev.kampr.shared.model.TileLayout
import dev.kampr.shared.model.TileLeast
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.model.TileRect
import dev.kampr.shared.model.outline
import dev.kampr.shared.model.placed
import dev.kampr.shared.model.span
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val A = TileNode.Leaf("a")
private val B = TileNode.Leaf("b")
private val D = TileNode.Leaf("d")
private val TREE = TileNode.Split(false, 400, A, TileNode.Split(true, 500, B, D))
private val LEAST = TileLeast(100f, 80f)

private fun place(width: Float, height: Float = 601f, chosen: Map<String, Int> = emptyMap()): TileLayout = TREE.placed(TileRect(0f, 0f, width, height), 1f, LEAST) { chosen[it] }

class TileLayoutTest {
    @Test
    fun everyPixelBelongsToOneCellOrOneGap() {
        for (width in listOf(333f, 1001f, 1440f)) {
            val cells = place(width).cells
            val a = cells.getValue("a")
            val b = cells.getValue("b")
            val d = cells.getValue("d")
            assertEquals(a.right + 1f, b.left, "$width")
            assertEquals(width, b.right, "$width")
            assertEquals(b.left, d.left, "$width")
            assertEquals(b.bottom + 1f, d.top, "$width")
            assertEquals(601f, d.bottom, "$width")
            assertEquals(601f, a.height, "$width")
        }
        assertEquals(400f, place(1001f).cells.getValue("a").width)
    }

    @Test
    fun aChosenRatioMovesOnlyItsOwnDivider() {
        val moved = place(1001f, chosen = mapOf("" to 600))
        assertEquals(600f, moved.cells.getValue("a").width)
        assertEquals(300f, moved.cells.getValue("b").height)
        val inner = place(1001f, chosen = mapOf("1" to 250))
        assertEquals(400f, inner.cells.getValue("a").width)
        assertEquals(150f, inner.cells.getValue("b").height)
    }

    @Test
    fun aDividerStopsAtTheLeastSizeOfWhatIsOnEitherSideOfIt() {
        val divider = place(1001f).dividers.first { it.path == "" }
        assertEquals(100, divider.ratioAt(-500f))
        assertEquals(900, divider.ratioAt(5000f))
        assertEquals(450, divider.ratioAt(450f))
        assertEquals(410, divider.moved(10f))
        assertEquals(listOf("a") to listOf("b", "d"), divider.before to divider.after)
        assertEquals(900f, place(1001f, chosen = mapOf("" to 990)).cells.getValue("a").width)
    }

    @Test
    fun aWindowTooSmallForTheLeastLeavesTheSplitWhereItWas() {
        val tight = place(151f)
        assertEquals(60f, tight.cells.getValue("a").width, "no room for two, so the split's own 40/60 stands")
        val divider = tight.dividers.first { it.path == "" }
        assertEquals(60f, place(151f, chosen = mapOf("" to 100)).cells.getValue("a").width)
        assertTrue(divider.low <= divider.ratio && divider.ratio <= divider.high)
        assertTrue(place(0f, 0f).cells.values.all { it.width >= 0f && it.height >= 0f })
    }

    @Test
    fun aShrinkingWindowClampsAChosenRatioAndAGrowingOneGivesItBack() {
        val chosen = mapOf("" to 850)
        assertEquals(850f, place(1001f, chosen = chosen).cells.getValue("a").width)
        assertEquals(300f, place(401f, chosen = chosen).cells.getValue("a").width)
        assertEquals(850f, place(1001f, chosen = chosen).cells.getValue("a").width)
    }

    @Test
    fun theOutlineSaysTheShapeAndNotTheRatios() {
        assertEquals("r(a d(b d))", TREE.outline())
        assertEquals(TREE.outline(), TREE.copy(ratio = 700).outline())
    }

    @Test
    fun theSpanIsTheWholeTabInCells() {
        assertEquals(200 to 50, TREE.span { mapOf("a" to (80 to 50), "b" to (120 to 25), "d" to (120 to 25)).getValue(it) })
    }
}
