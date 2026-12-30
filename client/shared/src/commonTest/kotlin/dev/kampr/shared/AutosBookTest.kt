package dev.kampr.shared

import dev.kampr.shared.model.AutoDid
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.AutoWould
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class AutosBookTest {
    private var hub: String? = "H"
    private var writes = true
    private val sent = mutableListOf<ClientMsg.Manage>()
    private val book = AutosBook({ hub }, { writes }) { sent += it as ClientMsg.Manage }

    private fun answer(msg: ClientMsg.Manage, ok: Boolean = true, say: ServerMsg.Managed.() -> ServerMsg.Managed = { this }) = book.acked(ServerMsg.Managed(msg.request.op, ok, null, rid = msg.rid).say())

    private fun told() {
        book.ask()
        answer(sent.last()) { copy(autos = AUTOS) }
        sent.clear()
    }

    private fun last() = sent.last { it.request !is AutoOp.ListAll }

    @Test
    fun aListIsAskedForAndOnlyTheLatestAnswerIsTaken() {
        book.ask()
        book.ask()
        answer(sent[0]) { copy(autos = AUTOS.copy(paused = true)) }
        assertNull(book.autos)
        answer(sent[1]) { copy(autos = AUTOS) }
        assertEquals(AUTOS, book.autos)
        book.ask()
        answer(sent[2], ok = false) { copy(message = "not now") }
        assertEquals("not now" to AUTOS, book.failed to book.autos)
        hub = null
        book.ask()
        assertEquals("this node keeps no automations", book.failed)
        assertEquals(3, sent.size)
    }

    @Test
    fun aSwitchMovesAtOnceAndARefusalAsksForTheTruth() {
        told()
        book.turn(REVIEW, false)
        assertFalse(book.autos!!.rules.first { it.id == "R1" }.enabled)
        assertEquals<Any>(AutoOp.SetRule("H", REVIEW.copy(enabled = false)), last().request)
        book.turn(REVIEW, true)
        assertEquals(1, sent.size, "one at a time")
        answer(last(), ok = false) { copy(message = "full devices only") }
        assertEquals("full devices only", book.refused)
        assertTrue(sent.last().request is AutoOp.ListAll)
        book.pause(true)
        assertTrue(book.autos!!.paused)
        assertNull(book.refused)
    }

    @Test
    fun whatAPressStartedIsSaid() {
        told()
        book.run("W1")
        assertEquals(setOf("W1"), book.working)
        answer(last()) { copy(pane = "S/f:9") }
        assertEquals("Look again" to "S/f:9", book.did?.let { it.what to it.pane })
        assertEquals(emptySet(), book.working)
        book.now(REVIEW, KLAXON)
        assertNull(book.did)
        answer(last())
        assertEquals("Review it", book.did?.what)
    }

    @Test
    fun aPressThatHasToWaitSaysWhatFor() {
        book.ask()
        answer(sent.last()) { copy(autos = AUTOS.copy(queue = AUTO_QUEUE)) }
        for ((id, name) in listOf("W1" to "Look again", "Q1" to "Review it")) {
            book.run(id)
            answer(last()) { copy(queued = "offline") }
            assertEquals(AutoDid(name, null, "offline"), book.did)
        }
    }

    @Test
    fun aRuleIsLeftOnlyOnceItIsKept() {
        told()
        var left = 0
        book.save(REVIEW) { left++ }
        answer(last(), ok = false)
        assertEquals(0 to "it was refused", left to book.refused)
        book.save(REVIEW) { left++ }
        answer(last())
        assertEquals(1, left)
    }

    @Test
    fun aThingAndATrialAreTheirOwnAnswers() {
        told()
        book.look("a")
        val first = last()
        book.look("b")
        answer(first) { copy(about = AutoAbout("pr", "a")) }
        assertEquals("b" to null, book.thing?.let { it.key to it.about })
        answer(last()) { copy(about = AutoAbout("pr", "b")) }
        assertEquals("b", book.thing?.about?.title)
        book.tryOut(REVIEW)
        val asked = last()
        book.forgetTry()
        answer(asked) { copy(would = listOf(AutoWould("t"))) }
        assertNull(book.tried, "the rule moved on")
        book.tryOut(REVIEW)
        answer(last()) { copy(would = emptyList()) }
        assertEquals(emptyList(), book.tried?.would)
    }

    @Test
    fun aDroppedSocketTakesEveryAnswerWithIt() {
        told()
        book.tryOut(REVIEW)
        book.run("W1")
        book.dropped()
        assertEquals(emptySet(), book.working)
        assertEquals("the connection dropped before it answered", book.refused)
        assertEquals(book.refused, book.tried?.failed)
    }

    @Test
    fun aDeviceThatMayNotChangeAnythingSendsNothing() {
        told()
        writes = false
        book.turn(REVIEW, false)
        book.run("W1")
        book.save(REVIEW) {}
        assertEquals(emptyList(), sent)
    }
}
