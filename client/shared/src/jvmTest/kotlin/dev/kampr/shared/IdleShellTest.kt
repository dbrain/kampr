package dev.kampr.shared

import dev.kampr.shared.model.Filter
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.SeenDone
import dev.kampr.shared.model.cohorts
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.parseTerm
import dev.kampr.shared.model.unreadDone
import dev.kampr.shared.ui.fleetWord
import dev.kampr.shared.ui.paneSpoken
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

// docs/28: an agent's shell sitting at its prompt is `idle`. It is neither running nor asking, so
// it is in nothing that counts either: not the needs-you list, not a notification, not a waiting or
// working filter, not an agent's running count, not the Fleet board.
private const val SHELL = "01JNODE/fleet:SH"

private val FRAME = """{"t":"herd","nodes":[{"id":"01JNODE","name":"dev","kind":"local","online":true}],
  "panes":[{"id":"$SHELL","node_id":"01JNODE","agent_status":"idle","label":"bash","rows":30,
    "fleet":{"cohort":"c1","grant":"Claude on dev","label":"~/dev/kampr","command":"bash","state":"idle",
             "shell":{"prompts":3,"exit_code":0},"started_unix":1}}]}"""

private fun KamprStore.take(frame: String) = accept(Wire.decode(frame) ?: error("undecodable: $frame"))

class IdleShellTest {
    @Test
    fun anIdleShellIsNeitherRunningNorAskingAnywhere() {
        val store = KamprStore().apply { take(FRAME) }
        val herd = store.herd.value
        val pane = herd.panes.single()
        val fleet = pane.fleet!!
        assertTrue(fleet.isIdle)
        assertFalse(fleet.isWaiting || fleet.isFinished)
        assertEquals(3, fleet.shell?.prompts)
        assertEquals(0, fleet.shell?.exitCode)

        assertEquals(emptyList(), store.blocked(), "needs-you")
        assertEquals(emptyList(), store.triage(), "triage")
        assertEquals(emptyList(), herd.unreadDone(SeenDone()), "notifications")
        assertEquals(emptyList(), herd.cohorts(), "the Fleet board")
        for (term in listOf("is:waiting", "is:working")) {
            val shown = herd.filtered(Filter(listOf(parseTerm(term)!!)), emptyList()).panes
            assertEquals(emptyList(), shown.map { it.id }, term)
        }
        val agent = herd.groups().single().agents.single()
        assertEquals(0 to 1, agent.running to agent.runs.size, "the agent's running count")

        val spoken = paneSpoken(pane, 0.0)
        assertTrue("Idle" in spoken && "Working" !in spoken, spoken)
        assertEquals("shell · idle", fleetWord(fleet, phoneTokens().color).first)
    }
}
