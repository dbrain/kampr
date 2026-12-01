package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val PANE = "01JNODE/m:s1"

class PendingSendsTest {
    private val store = KamprStore()
    private val pane = store.pane(PANE)

    private fun send(text: String, id: String) = pane.sends.sent(text, pane.turns, emptyList(), delivered = true, at = 0.0, id = id)

    private fun stands(id: String, state: String, why: String? = null) = store.accept(ServerMsg.ConvoInput(PANE, id, state, why))

    private fun records(id: String, text: String, role: String = "user") = store.accept(ServerMsg.ConvoTurn(PANE, listOf(Turn(id, role, blocks = listOf(Block.Md(text))))))

    private val states get() = pane.sends.all.map { it.id to it.state }

    @Test
    fun theFrameIsReadAndOneMissingItsNameIsNot() {
        assertEquals(
            ServerMsg.ConvoInput(PANE, "m1", "kept", "too late"),
            Wire.decode("""{"t":"convo.input","pane":"$PANE","id":"m1","state":"kept","text":"too late"}"""),
        )
        for (missing in listOf("pane", "id", "state")) {
            val whole = listOf("pane", "id", "state").filter { it != missing }.joinToString(",") { "\"$it\":\"x\"" }
            assertNull(Wire.decode("""{"t":"convo.input",$whole}"""), "decoded without $missing")
        }
    }

    @Test
    fun eachAnswerMovesOnlyTheMessageItNames() {
        for ((state, want) in listOf(
            "queued" to PendingSend.State.Queued,
            "refused" to PendingSend.State.Undelivered,
            "kept" to PendingSend.State.Kept,
            "submitted" to PendingSend.State.Delivered,
            "unconfirmed" to PendingSend.State.Sending,
            "done" to null,
            "withdrawn" to null,
            "a later build's word" to PendingSend.State.Sending,
        )) {
            send("one", "m1")
            send("two", "m2")
            stands("m1", state)
            assertEquals(listOfNotNull(want?.let { "m1" to it }, "m2" to PendingSend.State.Sending), states, state)
            assertEquals("", pane.draft, "$state put words nobody asked for in the box")
            pane.sends.dismiss("m1")
            pane.sends.dismiss("m2")
        }
    }

    // A prompt recalled from a queue is never recorded, so sending the same words again is owed its own.
    @Test
    fun aRecalledQueueIsOwedNoRecords() {
        for (recalled in listOf(true, false)) {
            send("again", "m1")
            pane.sends.heard(pane.turns, listOf(Queued("again")))
            assertEquals(emptyList(), states, "the queue has it")
            if (recalled) pane.sends.recalled()
            pane.sends.heard(pane.turns, emptyList())
            send("again", "m2")
            records("t-$recalled", "again")
            assertEquals(if (recalled) emptyList() else listOf("m2" to PendingSend.State.Sending), states, "$recalled")
            pane.sends.dismiss("m2")
            pane.sends.recalled()
        }
    }

    @Test
    fun aMessageBeingTakenBackIsNotQueuedAgainByALateAnswer() {
        send("one", "m1")
        pane.sends.withdrawing("m1")
        stands("m1", "queued")
        assertEquals(listOf("m1" to PendingSend.State.Withdrawing), states)
        stands("m1", "withdrawn")
        assertEquals("one", pane.draft)
        assertEquals(emptyList(), states)
    }

    // What the box took is the operator's turn until its record, and a late word about a send that
    // did not go is not proof that it did.
    @Test
    fun aSubmittedMessageIsDeliveredUntilItsRecordAndARefusedOneIsNot() {
        send("one", "m1")
        pane.sends.unseen("m1")
        stands("m1", "submitted")
        assertEquals(listOf("m1" to PendingSend.State.Delivered), states)
        stands("m1", "unconfirmed")
        assertEquals(listOf("m1" to PendingSend.State.Delivered), states)
        records("u1", "one")
        assertEquals(emptyList(), states)
        send("two", "m2")
        stands("m2", "refused", "a question is up")
        stands("m2", "submitted")
        assertEquals(listOf("m2" to PendingSend.State.Undelivered), states)
        assertEquals("a question is up", pane.sends.all.single().why)
    }

    // A reply to what was asked before it is recorded first.
    @Test
    fun aKeptMessageStandsUntilItsOwnRecord() {
        send("one", "m1")
        pane.sends.withdrawing("m1")
        stands("m1", "kept", "muffit had already taken it")
        records("a1", "still on the last thing", role = "assistant")
        assertEquals(listOf("m1" to PendingSend.State.Kept), states)
        records("u1", "one")
        assertEquals(emptyList(), states)
    }

    // muffit joins what waited through one model call into one record.
    @Test
    fun messagesRecordedTogetherAreEachRetired() {
        send("first\n\nof two parts", "m1")
        send("second", "m2")
        send("third", "m3")
        records("u1", "first\n\nof two parts\n\nsecond")
        assertEquals(listOf("m3" to PendingSend.State.Sending), states)
        send("second", "m4")
        records("u1", "first\n\nof two parts\n\nsecond")
        assertEquals(listOf("m3", "m4"), states.map { it.first }, "a record from before the press was taken for it")
        records("u2", "third\n\nsecond")
        assertEquals(emptyList(), states)
    }
}
