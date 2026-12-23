package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val PANE = "01JNODE/w1:p1"

// A map watches a pane for its grid alone, so the pane screen it leads to is the viewer that asks
// for the history and the transcript.
class WatchWantsTest {
    @Test
    fun aQuestionLeftFromAnEarlierWatchIsForgottenByTheNextAndKeptByASecondViewer() {
        val scope = CoroutineScope(SupervisorJob())
        val store = KamprStore()
        val connection = KamprConnection(scope, store)
        val asked = ServerMsg.Pending(PANE, "Proceed?", emptyList(), "screen")
        try {
            connection.watch(PANE)
            store.accept(asked)
            connection.watch(PANE, "map")
            assertEquals(asked, store.pane(PANE).pending, "a second viewer takes nothing away")
            connection.unwatch(PANE)
            connection.unwatch(PANE, "map")
            connection.watch(PANE)
            assertNull(store.pane(PANE).pending)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun aViewerThatWantsMoreAsksForItAndAReconnectAsksForTheSame() {
        val node = StubNode()
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        val store = KamprStore()
        val connection = KamprConnection(scope, store)
        val watches = { node.received.filter { it.contains("\"watch\"") } }
        fun wants(frame: String) = frame.contains("\"scrollback\":true") to frame.contains("\"conversation\":true")
        try {
            runBlocking {
                connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("hello") { store.hello.value != null }
                connection.watch(PANE, "map", scrollback = false, conversation = false)
                until("the bare watch") { watches().size == 1 }
                assertEquals(false to false, wants(watches().last()))

                node.stop()
                until("the socket to drop") { store.status.value !is ConnectionStatus.Live }
                node.start()
                until("the re-watch", timeoutMs = 30_000) { watches().size == 2 }
                assertEquals(false to false, wants(watches().last()), "a reconnect asks for what was asked for")

                connection.watch(PANE)
                until("the whole watch") { watches().size == 3 }
                assertEquals(true to true, wants(watches().last()))
                connection.watch(PANE, "map", scrollback = false, conversation = false)
                connection.unwatch(PANE, "map")
                connection.reflow(PANE, 40)
                until("the reflow") { watches().size == 4 }
                assertEquals(true to true, wants(watches().last()), "a lesser viewer takes nothing away")
            }
        } finally {
            connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }
}
