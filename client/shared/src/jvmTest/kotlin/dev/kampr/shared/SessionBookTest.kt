package dev.kampr.shared

import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.ListView
import dev.kampr.shared.model.SessionBook
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.util.isoOfUnix
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals

private const val T = 1_766_491_200L
private const val H = 3600L

class SessionBookTest {
    private val prefs = MemoryPrefs()
    private var now = T
    private var herd = Herd(nodes = listOf(NodeInfo("n", "desk")), known = true)
    private val book by lazy { SessionBook(prefs, { herd }) { now } }

    private fun pane(name: String, created: Long, changed: Long = T - 30 * H, status: String = "idle") = PaneInfo(id = "n/$name", nodeId = "n", agent = "claude", agentStatus = status, createdUnix = created, updatedAt = isoOfUnix(changed))

    private fun stand(vararg panes: PaneInfo) {
        herd = herd.copy(panes = panes.toList())
        book.moved(herd)
    }

    @Test
    fun aSessionThatMovesJoinsTheEndAndNothingElseShifts() {
        stand(pane("a", 1), pane("b", 2), pane("c", 3))
        book.told(mapOf("n/a" to T - H))
        assertEquals(listOf("n/a"), book.sections.regulars)
        stand(pane("a", 1), pane("b", 2), pane("c", 3, T, "working"))
        assertEquals(listOf("n/c"), book.sections.moved)
        stand(pane("a", 1, T, "blocked"), pane("b", 2, T, "done"), pane("c", 3, T, "working"))
        assertEquals(listOf("n/a"), book.sections.regulars)
        assertEquals(listOf("n/c", "n/b"), book.sections.moved)
    }

    @Test
    fun aRowOpenedKeepsItsPlaceUntilAnotherIsOpened() {
        stand(pane("a", 1), pane("b", 2, T, "done"))
        book.told(mapOf("n/a" to T - H))
        assertEquals(listOf("n/b"), book.sections.moved)
        now = T + 60
        book.opened("n/b")
        stand(pane("a", 1), pane("b", 2, T))
        assertEquals(listOf("n/b"), book.sections.moved, "it left under the finger that opened it")
        book.left("n/b")
        book.opened("n/a")
        assertEquals(listOf("n/a", "n/b"), book.sections.regulars)
        assertEquals(emptyList(), book.sections.moved)
    }

    @Test
    fun whatThisDeviceOpenedIsRememberedWithoutAHubThatKeepsIt() {
        stand(pane("a", 1), pane("b", 2))
        book.opened("n/b")
        book.show(ListView.Machines)
        val again = SessionBook(prefs, { herd }) { now }
        again.moved(herd)
        assertEquals(listOf("n/b"), again.sections.regulars)
        assertEquals(ListView.Machines, again.view)
    }

    @Test
    fun aDeviceThatHasSeenNothingIsNotShownOnlyAFold() {
        stand(pane("a", 1), pane("b", 2, T - 50 * H))
        assertEquals(listOf("n/a"), book.sections.moved, "the newest change is what an unvisited list counts back from")
        stand(PaneInfo(id = "n/c", nodeId = "n"))
        assertEquals(true, book.sections.onlyQuiet)
    }

    @Test
    fun aRunOfTheFleetIsNotASession() {
        stand(pane("a", 1), pane("run", 2, T, "working").copy(fleet = FleetInfo(cohort = "c", command = "ls")))
        assertEquals(emptyList(), book.sections.run { regulars + moved + quiet } - "n/a")
    }
}
