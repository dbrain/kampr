package dev.kampr.shared

import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.groups
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals

// `by_creation` in kampr-client's herd.rs is the same order for the terminal client.
class PaneOrderTest {
    private fun pane(id: String, created: Long?, status: String) = PaneInfo(id = "n/$id", nodeId = "n", agent = "claude", agentStatus = status, createdUnix = created)

    private fun order(panes: List<PaneInfo>) = Herd(nodes = listOf(NodeInfo(id = "n", kind = "local")), panes = panes).groups().single().panes.map { it.id }

    @Test
    fun aMachinesPanesStandInTheOrderTheyWereMadeAndOneWithNoTimeIsLast() {
        val panes = listOf(pane("a", null, "blocked"), pane("d", 20, "idle"), pane("c", 20, "blocked"), pane("b", 30, "done"), pane("e", 10, "unknown"))
        assertEquals(listOf("n/e", "n/c", "n/d", "n/b", "n/a"), order(panes))
    }

    @Test
    fun whatAPaneIsDoingNeverMovesIt() {
        val statuses = listOf("blocked", "done", "working", "idle", "unknown")
        for (first in statuses) {
            for (second in statuses) {
                assertEquals(listOf("n/a", "n/b"), order(listOf(pane("b", 2, second), pane("a", 1, first))), "$first, $second")
            }
        }
    }
}
