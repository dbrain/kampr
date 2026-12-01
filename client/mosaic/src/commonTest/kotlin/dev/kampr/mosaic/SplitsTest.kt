package dev.kampr.mosaic

import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

private val TAB = tabPlace("n1/k:a", "r(n1/p1 n1/p2)")

private fun on(prefs: MemoryPrefs) = MosaicState(prefs, KamprConnection(CoroutineScope(Job()), KamprStore())).also { it.restore() }

private fun MosaicState.grid() = gridPlace(MosaicShape(listOf(2)), panes)

class SplitsTest {
    @Test
    fun ratiosSurviveEncodingAndNonsenseIsDropped() {
        val splits = Splits().with(TAB, "", 300).with(TAB, "1", 700).with(pairPlace(true), "", 420)
        assertEquals(splits, Splits.decode(splits.encode()))
        assertEquals(Splits(), Splits.decode(null))
        assertEquals(Splits(), Splits.decode("junk\nn1/k:a\tx\t=0,1=1000,0=abc\na\tb"))
    }

    @Test
    fun aRatioIsForgottenWhenItIsResetOrTheTabIsCutAnotherWay() {
        val splits = Splits().with(TAB, "", 300)
        assertEquals(300, splits.ratio(TAB, ""))
        assertNull(splits.ratio(TAB.copy(panes = "d(n1/p1 n1/p2)"), ""))
        assertEquals(Splits(), splits.with(TAB, "", null))
        val other = TAB.copy(panes = "r(n1/p1 n1/p3)")
        assertNull(splits.with(other, "1", 200).ratio(TAB, ""), "the tab as it is now replaces the tab as it was")
    }

    @Test
    fun theOldestTabsAreLetGo() {
        val many = (0 until 40).fold(Splits()) { splits, at -> splits.with(tabPlace("tab$at", ""), "", 300) }
        assertNull(many.ratio(tabPlace("tab0", ""), ""))
        assertEquals(300, many.ratio(tabPlace("tab39", ""), ""))
    }

    @Test
    fun theGridIsTheSplitTreeOfItsShape() {
        val three = MosaicShape(listOf(2, 1)).tree(listOf("a", "b", "c"))
        val top = TileNode.Split(false, 500, TileNode.Leaf("a"), TileNode.Leaf("b"))
        assertEquals(TileNode.Split(true, 500, top, TileNode.Leaf("c")), three)
        val stack = MosaicShape(listOf(1, 1, 1)).tree(listOf("a", "b", "c")) as TileNode.Split
        assertEquals(333, stack.ratio)
        assertEquals(500, (stack.second as TileNode.Split).ratio)
        assertEquals(TileNode.Leaf("a"), MosaicShape(listOf(1)).tree(listOf("a")))
    }

    @Test
    fun aDividerIsPartOfTheLayoutThatIsSaved() {
        val prefs = MemoryPrefs()
        val mosaic = on(prefs)
        mosaic.add("n1/p1")
        mosaic.add("n1/p2")
        mosaic.save()
        mosaic.divide(mosaic.grid(), "", 640)
        assertFalse(mosaic.saved, "a dragged divider is something to save")
        assertNull(on(prefs).splits.ratio(mosaic.grid(), ""), "and nothing keeps it until it is")
        mosaic.divide(TAB, "", 300)
        mosaic.save()
        assertTrue(mosaic.saved)

        val restored = on(prefs)
        assertEquals(640, restored.splits.ratio(restored.grid(), ""))
        assertEquals(300, restored.splits.ratio(TAB, ""))
        restored.move("n1/p2", 0)
        assertEquals(640, restored.splits.ratio(restored.grid(), ""), "a reorder moves the panes, not the dividers")
    }

    @Test
    fun changingThePanesForgetsTheGridAndKeepsTheTabs() {
        val changes = listOf<Pair<String, (MosaicState) -> Unit>>(
            "add" to { it.add("n1/p3") },
            "remove" to { it.remove("n1/p1") },
            "arrange" to { it.arrange(listOf("n1/p1", "n1/p9"), stacked = false) },
            "closed" to {
                it.reconcile(Herd(nodes = listOf(NodeInfo("n1", kind = "local")), panes = listOf(PaneInfo("n1/p1", "n1")), known = true))
            },
        )
        for ((what, change) in changes) {
            val prefs = MemoryPrefs()
            val mosaic = on(prefs)
            mosaic.add("n1/p1")
            mosaic.add("n1/p2")
            mosaic.divide(mosaic.grid(), "", 640)
            mosaic.divide(TAB, "", 300)
            mosaic.save()
            val before = on(prefs)
            val place = before.grid()
            change(before)
            assertNull(before.splits.ratio(place, ""), what)
            assertEquals(300, before.splits.ratio(TAB, ""), what)
            if (what == "closed") {
                assertTrue(before.saved, "the saved layout lost the closed pane and its divider together")
                assertNull(on(prefs).splits.ratio(place, ""), "a closed pane's divider is not brought back")
            }
        }
    }
}
