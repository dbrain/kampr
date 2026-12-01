package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals

private const val PANE = "01JNODE/w1:p1"

class PastedWireTest {
    @Test
    fun aTypedPasteSaysNothingNewAndAQuietOneSaysSo() {
        assertEquals(
            """{"t":"paste","pane":"$PANE","b64":"aGk=","name":"a"}""",
            Wire.encode(ClientMsg.Paste(PANE, "aGk=", "a")),
        )
        assertEquals(
            """{"t":"paste","pane":"$PANE","b64":"aGk=","name":"a","typed":false,"id":"c1"}""",
            Wire.encode(ClientMsg.Paste(PANE, "aGk=", "a", typed = false, id = "c1")),
        )
    }

    @Test
    fun theAnswerReadiesTheFileItNamesAndNoOther() {
        val store = KamprStore()
        val files = store.pane(PANE).files
        val mine = files.add("shot.png", byteArrayOf(1))
        val other = files.add("log.txt", byteArrayOf(2))

        store.accept(
            Wire.decode("""{"t":"pasted","pane":"$PANE","id":"${mine.id}","path":"/p/shot-1.png","text":"/p/shot-1.png "}""")!!,
        )
        store.accept(Wire.decode("""{"t":"pasted","pane":"$PANE","id":"${other.id}","refused":"too big"}""")!!)
        store.accept(Wire.decode("""{"t":"pasted","pane":"$PANE","id":"someone-elses","path":"/p/x"}""")!!)

        assertEquals(
            listOf(PendingFile.State.Ready("/p/shot-1.png", "/p/shot-1.png "), PendingFile.State.Refused("too big")),
            files.all.map { it.state },
        )
    }

    // A whole day's pictures are not kept for a box that could still hand one back.
    @Test
    fun onlySoManyBytesOfPlacedAndSentPicturesAreKept() {
        val pane = KamprStore().pane(PANE)
        val bytes = ByteArray(8 * 1024 * 1024)
        repeat(5) {
            val file = pane.files.add("shot$it.png", bytes, inline = true, picture = true)
            pane.files.answered(ServerMsg.Pasted(PANE, file.id, path = "/p/$it", text = "\u001b[200~/p/$it\u001b[201~"))
        }
        assertEquals(listOf("shot2.png", "shot3.png", "shot4.png"), pane.files.all.map { it.name })

        repeat(5) { n -> pane.sends.sent("say $n", emptyList(), emptyList(), true, n.toDouble(), files = listOf(PendingFile("f$n", "shot.png", bytes, PendingFile.State.Ready("/p", "/p ")))) }
        assertEquals(listOf(0, 0, bytes.size, bytes.size, bytes.size), pane.sends.all.map { it.files.single().bytes.size })
    }

    @Test
    fun aPaneErrorWithNoIdRefusesOnlyWhatIsStillOnItsWay() {
        val store = KamprStore()
        val files = store.pane(PANE).files
        val ready = files.add("a", byteArrayOf(1))
        store.accept(ServerMsg.Pasted(PANE, ready.id, path = "/p/a", text = "/p/a "))
        files.add("b", byteArrayOf(2))

        store.accept(ServerMsg.Failure("node_offline", "the node serving this pane left the herd", PANE))

        assertEquals(
            listOf(PendingFile.State.Ready("/p/a", "/p/a "), PendingFile.State.Refused("the node serving this pane left the herd")),
            files.all.map { it.state },
        )
    }
}
