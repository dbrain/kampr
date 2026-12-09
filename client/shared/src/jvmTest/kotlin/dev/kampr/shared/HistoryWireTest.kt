package dev.kampr.shared

import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.HistoryEntry
import dev.kampr.shared.wire.HistoryExit
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.OutputHit
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals

private fun json(text: String) = Wire.json.parseToJsonElement(text)

// docs/30's wire table, as the client writes and reads it. Additive: every frame here is one an
// older node ignores and an older client never sends.
class HistoryWireTest {
    @Test
    fun theOpsEncodeAsTheWireTableSays() {
        val cases = listOf(
            ManageOp.HistoryList("01JNODE") to """{"t":"manage","op":"history.list","node":"01JNODE"}""",
            ManageOp.HistoryList("01JNODE", "deploy", "Claude on dev", listOf("01JNODE/n:01A"), 1765260042, 20) to
                """{"t":"manage","op":"history.list","node":"01JNODE","query":"deploy","grant":"Claude on dev","ids":["01JNODE/n:01A"],"before":1765260042,"limit":20}""",
            ManageOp.HistorySearch("01JNODE", "cargo test") to """{"t":"manage","op":"history.search","node":"01JNODE","query":"cargo test"}""",
            ManageOp.HistorySearch("01JNODE", "x", includeEnded = false, limit = 5) to
                """{"t":"manage","op":"history.search","node":"01JNODE","query":"x","include_ended":false,"limit":5}""",
            ManageOp.PaneTags("01JNODE/w1:p1", listOf("deploy", "ci")) to """{"t":"manage","op":"pane.tags","at":"01JNODE/w1:p1","tags":["deploy","ci"]}""",
            ManageOp.PaneTags("01JNODE/w1:p1", emptyList()) to """{"t":"manage","op":"pane.tags","at":"01JNODE/w1:p1","tags":[]}""",
            ManageOp.FleetRun("01JNODE", "C1", "make", tags = listOf("deploy")) to
                """{"t":"manage","op":"fleet.run","node":"01JNODE","cohort":"C1","command":"make","tags":["deploy"]}""",
            ManageOp.FleetRun("01JNODE", "C1", "make") to """{"t":"manage","op":"fleet.run","node":"01JNODE","cohort":"C1","command":"make"}""",
        )
        for ((op, wire) in cases) assertEquals(json(wire), json(Wire.encode(ClientMsg.Manage(op))), op.toString())
    }

    @Test
    fun aPaneCarriesItsTagsAndNoneWhenAbsent() {
        val herd = Wire.decode(
            """{"t":"herd","nodes":[],"panes":[{"id":"n/w1:p1","node_id":"n","tags":["deploy","ci"]},{"id":"n/w1:p2","node_id":"n"}]}""",
        ) as ServerMsg.Herd
        assertEquals(listOf(listOf("deploy", "ci"), emptyList()), herd.panes.map { it.tags })
    }

    @Test
    fun historyListsArchivedSessions() {
        val ack = Wire.decode(
            """{"t":"managed","op":"history.list","ok":true,"rid":"r","more":true,"history":[""" +
                """{"id":"01JNODE/n:01A","node_id":"01JNODE","session":"01A","kind":"native","label":"build","command":"cargo test",""" +
                """"cwd":"/home/me/x","tags":["deploy"],"started_unix":1765260000,"ended_unix":1765260042,"exit":{"code":1},"bytes":123},""" +
                """{"id":"01JNODE/fleet:01B","node_id":"01JNODE","session":"01B","kind":"fleet","command":"make","cohort":"C","grant":"Claude on dev","ended_unix":1765260000,"exit":{}}]}""",
        ) as ServerMsg.Managed
        assertEquals(true, ack.more)
        assertEquals(
            listOf(
                HistoryEntry("01JNODE/n:01A", "01JNODE", "01A", "native", "build", "cargo test", "/home/me/x", null, null, listOf("deploy"), 1765260000, 1765260042, HistoryExit(code = 1), 123),
                HistoryEntry("01JNODE/fleet:01B", "01JNODE", "01B", "fleet", command = "make", cohort = "C", grant = "Claude on dev", endedUnix = 1765260000),
            ),
            ack.history,
        )
    }

    @Test
    fun searchAnswersWithHitsAndWhyItStopped() {
        val ack = Wire.decode(
            """{"t":"managed","op":"history.search","ok":true,"rid":"r","total":7,"scanned_bytes":4096,"stopped":"timeout","hits":[""" +
                """{"pane":"01JNODE/n:01A","line":"error: cargo","ended":true,"title":"build"},""" +
                """{"pane":"01JNODE/n:01C","line":"cargo ok","ended":false},""" +
                """{"pane":"01JNODE/n:01D","line":"cargo again","ended":1765260042}]}""",
        ) as ServerMsg.Managed
        assertEquals(7, ack.total)
        assertEquals("timeout", ack.stopped)
        assertEquals(
            listOf(
                OutputHit("01JNODE/n:01A", "error: cargo", ended = true, title = "build"),
                OutputHit("01JNODE/n:01C", "cargo ok"),
                OutputHit("01JNODE/n:01D", "cargo again", ended = true),
            ),
            ack.hits,
        )
    }

    @Test
    fun anAnswerToAnotherOpCarriesNeither() {
        val ack = Wire.decode("""{"t":"managed","op":"rename","ok":true}""") as ServerMsg.Managed
        assertEquals(null, ack.history)
        assertEquals(null, ack.hits)
    }
}
