package dev.kampr.shared

import dev.kampr.shared.model.AwayBook
import dev.kampr.shared.model.Herd
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.wire.AwayAgent
import dev.kampr.shared.wire.AwaySummary
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import dev.kampr.shared.wire.fields
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NOON = 1_766_491_200L
private const val HOUR = 3600L

private fun ms(seconds: Long) = seconds * 1000.0

private fun agentOn(node: String, updated: String?) = PaneInfo(id = "$node/w1:p1", nodeId = node, agent = "claude", updatedAt = updated)

private val AWAY_HERD = Herd(
    nodes = listOf(
        NodeInfo("A", "desk", ops = listOf("away.digest", "away.summary")),
        NodeInfo("B", "attic"),
        NodeInfo("C", "empty", ops = listOf("away.digest")),
    ),
    panes = listOf(agentOn("A", "2025-12-23T11:00:00Z"), agentOn("B", "2025-12-23T09:00:00Z")),
    known = true,
)

class AwayBookTest {
    private val sent = mutableListOf<ClientMsg.Manage>()
    private val prefs = MemoryPrefs()

    private fun book() = AwayBook(prefs, { AWAY_HERD }) { sent += it as ClientMsg.Manage }

    private fun answer(ask: ClientMsg.Manage, vararg agents: AwayAgent) = ServerMsg.Managed("away.digest", true, null, rid = ask.rid, agents = agents.toList())

    @Test
    fun theWindowOpensWhereTheyLeftOff() {
        val left = NOON - 2 * HOUR
        book().look(ms(left))
        val book = book()
        book.look(ms(NOON))
        book.look(ms(NOON + 5))
        book.open(ms(NOON + 5))
        assertEquals(left, book.since)
    }

    @Test
    fun theLastAnswerIsThereBeforeTheNextAndEachMachineReplacesItsOwn() {
        val first = book()
        first.open(ms(NOON - HOUR), hours = 8)
        first.acked(answer(sent.last(), AwayAgent("A/old", state = "finished", ended = NOON - 8 * HOUR - 60), AwayAgent("A/kept", state = "finished", ended = NOON - 2 * HOUR)))
        val book = book()
        book.open(ms(NOON), hours = 1)
        assertEquals(emptyList(), book.agents, "another window's answer")
        book.open(ms(NOON), hours = 8)
        assertEquals(listOf("A/kept"), book.agents.map { it.pane }, "what the window has moved past is gone")
        assertEquals(NOON - HOUR, book.toldAt)
        assertEquals(setOf("A"), book.waiting)
        book.acked(answer(sent.last(), AwayAgent("A/new", state = "finished", ended = NOON)))
        assertEquals(listOf("A/new"), book.agents.map { it.pane })
        assertEquals(NOON, book.toldAt)
    }

    @Test
    fun aMachineThatRefusesLeavesItsLastAnswerStanding() {
        val book = book()
        book.open(ms(NOON), hours = 8)
        book.acked(answer(sent.last(), AwayAgent("A/kept", state = "finished", ended = NOON)))
        book.open(ms(NOON + 60), hours = 8)
        book.acked(ServerMsg.Managed("away.digest", false, null, rid = sent.last().rid, message = "busy"))
        assertEquals(listOf("A/kept"), book.agents.map { it.pane })
        assertEquals("busy", book.failed["A"])
    }

    @Test
    fun onlyMachinesWithAgentsThatCanSayAreAsked() {
        val book = book()
        book.open(ms(NOON), hours = 1)
        assertEquals(listOf<ManageOp>(ManageOp.AwayDigest("A", NOON - HOUR)), sent.map { it.request })
        assertEquals(setOf("A"), book.waiting)
        assertEquals(setOf("B"), book.failed.keys)
        assertEquals("\"${NOON - HOUR}\"", sent.single().request.fields()["since"].toString())
    }

    @Test
    fun whatWantsSomebodyLeadsAndAnAnswerToAnEarlierWindowIsDropped() {
        val book = book()
        book.open(ms(NOON), hours = 1)
        book.open(ms(NOON), hours = 8)
        book.acked(answer(sent[0], AwayAgent("A/w1:p9")))
        assertEquals(emptyList(), book.agents)
        val told = listOf("working" to 9L, "finished" to 1L, "finished" to 5L, "asking" to 0L)
        book.acked(answer(sent[1], *told.map { (state, at) -> AwayAgent("A/$state$at", state = state, ended = at) }.toTypedArray()))
        assertEquals(listOf("A/asking0", "A/finished5", "A/finished1", "A/working9"), book.agents.map { it.pane })
        assertTrue(book.waiting.isEmpty())
    }

    @Test
    fun aSummaryIsAskedForOnceAndLandsOnItsAgent() {
        val book = book()
        book.open(ms(NOON), hours = 1)
        val agent = AwayAgent("A/w1:p1")
        book.acked(answer(sent[0], agent))
        assertEquals(1, sent.size, "nothing is summarised unasked")
        book.summarise(agent)
        book.summarise(agent)
        assertEquals(listOf<ManageOp>(ManageOp.AwaySummary("A/w1:p1", NOON - HOUR)), sent.drop(1).map { it.request })
        book.acked(ServerMsg.Managed("away.summary", false, null, rid = sent[1].rid, message = "out of usage"))
        assertEquals("out of usage", book.refused["A/w1:p1"])
        book.summarise(agent)
        book.acked(ServerMsg.Managed("away.summary", true, null, rid = sent[2].rid, summary = AwaySummary("Done.")))
        assertEquals("Done.", book.agents.single().summary?.text)
        assertTrue(book.refused.isEmpty() && book.summarising.isEmpty())
    }

    @Test
    fun aDroppedSocketLeavesNothingWaiting() {
        val book = book()
        book.open(ms(NOON), hours = 1)
        book.dropped()
        assertTrue(book.waiting.isEmpty())
        assertEquals(setOf("A", "B"), book.failed.keys)
    }

    @Test
    fun theNodesAnswerIsReadOffTheWire() {
        val ack = Wire.decode(
            """{"t":"managed","op":"away.digest","ok":true,"rid":"r","agents":[{"pane":"A/w1:p1","agent":"claude","state":"finished",""" +
                """"asked":"Fix it","did":"Fixed.","files":[{"path":"a.rs","added":3,"removed":1}],"changed":1,"later":true,""" +
                """"links":[{"url":"https://e.com/pull/7","pr":true}],"ended":5,"busy":90,""" +
                """"repo":{"root":"/w","branch":"main","commits":["x"],"committed":1,"uncommitted":0},""" +
                """"summary":{"text":"T","model":"m","usd":0.002,"tokens_in":900,"tokens_out":40}}]}""",
        ) as ServerMsg.Managed
        val agent = ack.agents!!.single()
        assertEquals("Fixed.", agent.did)
        assertEquals(3, agent.files.single().added)
        assertEquals(900, agent.summary?.tokensIn)
        assertEquals("/w", agent.repo?.root)
    }
}
