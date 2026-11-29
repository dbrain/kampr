package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.model.SubConversation
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.Wire
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val PANE = "01JNODE/m:s1"
private const val WORKER = "s1.s1"

private fun said(id: String, ok: Boolean, text: String? = null, sub: String = WORKER): ServerMsg = ServerMsg.ConvoSaid(PANE, sub, id, ok, text)

private fun SubConversation.say(text: String, id: String, delivered: Boolean = true) = sends.sent(text, turns, emptyList(), delivered, 0.0, id)

private fun KamprStore.reads(id: String, text: String) = accept(ServerMsg.ConvoTurn(PANE, listOf(Turn(id, "user", blocks = listOf(Block.Md(text)))), sub = WORKER))

private val SubConversation.states get() = sends.all.map { it.id to it.state }

class WorkerMessageTest {
    private val store = KamprStore()
    private val pane = store.pane(PANE)
    private val worker = pane.sub(WORKER)

    @Test
    fun aMessageToAWorkerIsNamedByItsOwnId() {
        val frame = Wire.json.parseToJsonElement(Wire.encode(ClientMsg.ConvoSay(PANE, WORKER, "use tabs", "m1"))).jsonObject
        assertEquals(
            mapOf("t" to "convo.say", "pane" to PANE, "sub" to WORKER, "text" to "use tabs", "id" to "m1"),
            frame.mapValues { it.value.jsonPrimitive.content },
        )
    }

    @Test
    fun theAnswerSaysWhetherItWasHandedOver() {
        assertEquals(
            ServerMsg.ConvoSaid(PANE, WORKER, "m1", ok = true, text = null),
            Wire.decode("""{"t":"convo.said","pane":"$PANE","sub":"$WORKER","id":"m1","ok":true}"""),
        )
        assertEquals(
            ServerMsg.ConvoSaid(PANE, WORKER, "m1", ok = false, text = "it has finished (completed)"),
            Wire.decode("""{"t":"convo.said","pane":"$PANE","sub":"$WORKER","id":"m1","ok":false,"text":"it has finished (completed)"}"""),
        )
        for (missing in listOf("pane", "sub", "id", "ok")) {
            val whole = listOf("\"pane\":\"p\"", "\"sub\":\"s\"", "\"id\":\"m\"", "\"ok\":true").filterNot { missing in it }
            assertNull(Wire.decode("""{"t":"convo.said",${whole.joinToString(",")}}"""), "decoded without $missing")
        }
    }

    @Test
    fun handedOverIsDeliveredAndOnlyTheOneItNames() {
        worker.say("use tabs", "m1")
        worker.say("and hurry", "m2")
        store.accept(said("m1", ok = true))
        assertEquals(listOf("m1" to PendingSend.State.Delivered, "m2" to PendingSend.State.Sending), worker.states)
        store.accept(said("m2", ok = true, sub = "s1.s2"))
        assertEquals(PendingSend.State.Sending, worker.sends.all.last().state, "another worker's answer was taken for this one's")
    }

    @Test
    fun aRefusalIsKeptWithItsReasonAndASecondTryClearsIt() {
        worker.say("use tabs", "m1")
        store.accept(said("m1", ok = false, text = "it has finished (completed)"))
        assertEquals(PendingSend.State.Undelivered, worker.sends.all.single().state)
        assertEquals("it has finished (completed)", worker.sends.all.single().why)
        worker.sends.resent("m1", worker.turns, emptyList(), true, 1.0)
        assertEquals(listOf("m1" to PendingSend.State.Sending), worker.states)
        assertNull(worker.sends.all.single().why)
    }

    @Test
    fun whatTheWorkerReadTakesItsPlace() {
        store.reads("u1", "use tabs")
        worker.say("use tabs", "m1")
        store.reads("u1", "use tabs")
        assertEquals(1, worker.sends.all.size, "a turn from before the press was taken for this one")
        store.accept(said("m1", ok = true))
        store.reads("u2", "use  tabs\n")
        assertTrue(worker.sends.all.isEmpty())
        store.accept(said("m1", ok = true))
        assertTrue(worker.sends.all.isEmpty(), "a late answer brought it back")
    }

    @Test
    fun aPageRetiresWhatATurnFrameWould() {
        worker.say("use tabs", "m1")
        store.accept(ServerMsg.Convo(PANE, "u1", false, listOf(Turn("u1", "user", blocks = listOf(Block.Md("use tabs")))), fresh = true, sub = WORKER))
        assertTrue(worker.sends.all.isEmpty())
    }

    @Test
    fun severalThatWaitedTogetherAreOneTurn() {
        worker.say("use tabs", "m1")
        worker.say("first this\n\nthen that", "m2")
        worker.say("and hurry", "m3")
        store.reads("u1", "use tabs\n\nfirst this\n\nthen that")
        assertEquals(listOf("m3" to PendingSend.State.Sending), worker.states)
    }

    @Test
    fun aMessageInsideAnotherOnesWordsIsNotIt() {
        worker.say("tabs", "m1")
        store.reads("u1", "use tabs everywhere")
        assertEquals(1, worker.sends.all.size)
    }

    @Test
    fun twoAlikeAreTwoReadings() {
        worker.say("again", "m1")
        worker.say("again", "m2")
        store.reads("u1", "again")
        store.reads("u1", "again")
        assertEquals(listOf("m2" to PendingSend.State.Sending), worker.states)
        store.reads("u2", "again")
        assertTrue(worker.sends.all.isEmpty())
    }

    @Test
    fun aMessageThatIsOnlyAPathIsNoTurnsWords() {
        worker.say("/home/u/.kampr/pastes/a.png", "m1")
        store.reads("u1", "use tabs")
        assertEquals(1, worker.sends.all.size)
    }

    @Test
    fun aDroppedSocketLeavesNothingSending() {
        worker.say("use tabs", "m1")
        worker.say("and hurry", "m2")
        store.accept(said("m1", ok = true))
        store.markStale()
        assertEquals(listOf("m1" to PendingSend.State.Delivered, "m2" to PendingSend.State.Unseen), worker.states)
    }

    @Test
    fun aRefusalOfThePaneIsARefusalOfWhatIsOnItsWay() {
        worker.say("use tabs", "m1")
        store.accept(ServerMsg.Failure("not_writer", "this device is read-only", PANE))
        assertEquals(PendingSend.State.Undelivered, worker.sends.all.single().state)
        assertEquals("this device is read-only", worker.sends.all.single().why)
    }

    @Test
    fun leavingThePaneKeepsTheWordsAndDropsTheTranscript() {
        store.reads("u1", "start")
        worker.draft = "half a thought"
        worker.say("use tabs", "m1")
        pane.sub("s1.s2")
        store.releaseConversation(PANE)
        assertNull(pane.subOrNull("s1.s2"))
        val kept = pane.sub(WORKER)
        assertEquals("half a thought", kept.draft)
        assertEquals(listOf("m1" to PendingSend.State.Sending), kept.states)
        assertTrue(kept.turns.isEmpty() && !kept.loaded, "a transcript nobody is reading was kept")
    }
}
