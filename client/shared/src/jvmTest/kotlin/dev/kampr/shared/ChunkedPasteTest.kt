package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.net.PASTE_CHUNK_CHARS
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.util.concurrent.Executors
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertTrue

private const val PANE = "01JNODE/w1:p1"
private val CHUNKING = HELLO.replace(""""conversation":true""", """"conversation":true,"paste.chunk":true""")
private val BODY = "QUJD".repeat(4 * PASTE_CHUNK_CHARS)

class ChunkedPasteTest {
    @Test
    fun aFileGoesUpOnlyAsTheNodeAsksForItAndTypingGoesAheadOfIt() = with(CHUNKING) { node, store, connection, send ->
        send(ClientMsg.Paste(PANE, BODY, "a.png", typed = false, id = "c1"))
        until("the paste to open") { node.frames("paste.open").isNotEmpty() }
        val open = node.frames("paste.open").single()
        assertEquals(BODY.length, open.getValue("size").jsonPrimitive.int)
        assertEquals("c1", open.getValue("id").jsonPrimitive.content)
        delay(200)
        assertEquals(0, node.frames("paste.chunk").size, "a chunk went before it was asked for")

        node.push("""{"t":"paste.more","rid":1,"n":2}""")
        until("two chunks") { node.frames("paste.chunk").size == 2 }
        send(ClientMsg.InputText(PANE, "typed"))
        until("the keystroke") { node.frames("input").isNotEmpty() }
        assertEquals(2, node.frames("paste.chunk").size, "more went than was asked for")

        repeat(20) { node.push("""{"t":"paste.more","rid":1,"n":1}""") }
        until("the rest of it") { node.sent() == BODY }
        assertEquals(0, node.frames("paste").size)
        assertEquals(0, store.pane(PANE).undelivered)
    }

    @Test
    fun aNodeThatDoesNotSaySoIsSentTheWholeFileAsOneFrame() = with(HELLO) { node, _, _, send ->
        send(ClientMsg.Paste(PANE, BODY, "a.png", id = "c1"))
        until("the paste") { node.frames("paste").isNotEmpty() }
        assertEquals(BODY, node.frames("paste").single().getValue("b64").jsonPrimitive.content)
        assertEquals(0, node.frames("paste.open").size)
    }

    @Test
    fun aNodeThatWantsNoMoreIsSentNoMore() = with(CHUNKING) { node, _, _, send ->
        send(ClientMsg.Paste(PANE, BODY, "a.png", id = "c1"))
        until("the paste to open") { node.frames("paste.open").isNotEmpty() }
        node.push("""{"t":"paste.stop","rid":1}""")
        node.push("""{"t":"paste.more","rid":1,"n":2}""")
        delay(300)
        assertEquals(0, node.frames("paste.chunk").size)
    }

    // The bytes are dropped with the socket, so a tile still saying it was on its way would be one
    // no answer ever comes for.
    @Test
    fun aFileTheSocketDiedUnderIsRefusedAndNeverResumed() = with(CHUNKING) { node, store, connection, send ->
        val tile = store.pane(PANE).files.add("a.png", ByteArray(1))
        send(ClientMsg.Paste(PANE, BODY, "a.png", typed = false, id = tile.id))
        send(ClientMsg.Paste(PANE, BODY, "b.png"))
        until("both to open") { node.frames("paste.open").size == 2 }
        node.push("""{"t":"paste.more","rid":1,"n":1}""")
        until("a chunk") { node.frames("paste.chunk").size == 1 }
        node.stop()
        until("the tile to be refused") {
            store.pane(PANE).files.all.single().state is PendingFile.State.Refused
        }
        until("the typed one to be said to be lost") { store.pane(PANE).undelivered > 0 }
        node.start()
        until("the reconnect", timeoutMs = 30_000) { node.accepted.get() == 2 }
        delay(500)
        node.push("""{"t":"paste.more","rid":1,"n":4}""")
        delay(300)
        assertEquals(1, node.frames("paste.chunk").size, "a dead socket's file went up the next one")
        assertIs<PendingFile.State.Refused>(store.pane(PANE).files.all.single().state)
    }

    @Test
    fun aFileIsUploadingUntilItsLastChunkAndLostWithTheSocketUntilItIsAnswered() {
        for (answered in listOf(false, true)) {
            with(CHUNKING) { node, store, _, send ->
                val tile = store.pane(PANE).files.add("a.png", ByteArray(1), inline = true)
                send(ClientMsg.Paste(PANE, BODY, "a.png", id = tile.id))
                send(ClientMsg.Paste(PANE, BODY, "unnamed.png"))
                until("the pastes to open") { node.frames("paste.open").size == 2 }
                node.push("""{"t":"paste.more","rid":1,"n":1}""")
                until("a chunk") { node.frames("paste.chunk").size == 1 }
                assertTrue(store.pane(PANE).files.all.single().uploading)
                for (rid in 1..2) node.push("""{"t":"paste.more","rid":$rid,"n":40}""")
                until("the rest of both") { node.sent().length == 2 * BODY.length }
                until("the tile to say it has left") { !store.pane(PANE).files.all.single().uploading }
                if (answered) {
                    node.push("""{"t":"pasted","pane":"$PANE","id":"${tile.id}","path":"/p/a","text":"\u001b[200~/p/a\u001b[201~"}""")
                    until("the answer") { store.pane(PANE).files.all.single().state is PendingFile.State.Placed }
                }
                node.stop()
                until("the socket to go") { store.status.value !is ConnectionStatus.Live }
                delay(200)
                assertEquals(!answered, store.pane(PANE).files.all.single().state is PendingFile.State.Refused, "answered: $answered")
                assertEquals(0, store.pane(PANE).undelivered, "one the node answers nothing for was all sent")
            }
        }
    }

    private fun with(
        greeting: String,
        body: suspend (StubNode, KamprStore, KamprConnection, suspend (ClientMsg) -> Unit) -> Unit,
    ) {
        val node = StubNode(greeting)
        node.start()
        val thread = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
        val scope = CoroutineScope(SupervisorJob() + thread)
        val store = KamprStore()
        val connection = KamprConnection(scope, store)
        try {
            runBlocking {
                store.pane(PANE)
                connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("hello") { store.hello.value != null }
                body(node, store, connection) { withContext(thread) { connection.send(it) } }
            }
        } finally {
            connection.disconnect()
            scope.cancel()
            thread.close()
            node.stop()
        }
    }
}

private fun StubNode.frames(tag: String): List<JsonObject> = received
    .map { Wire.json.parseToJsonElement(it).jsonObject }
    .filter { it["t"]?.jsonPrimitive?.content == tag }

private fun StubNode.sent(): String = frames("paste.chunk").joinToString("") { it.getValue("b64").jsonPrimitive.content }
