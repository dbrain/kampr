package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals

// Every reconnect asked the node for `/api/node` and the device list again, each time through a
// client made and closed for it, although nothing either answers can change without the node
// itself changing, or this device's own address or token.
class NodeDescribedOnceTest {
    // Not `/api/devices`: a socket that fails to open asks that too, to learn whether its token was
    // refused, and a node back in time to answer would be counted as asked again.
    private fun StubNode.described() = upgrades.count { "/api/node " in it.first() }

    private fun withPairedApp(block: suspend (AppState, StubNode) -> Unit) {
        val node = StubNode()
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        val prefs = MemoryPrefs().apply {
            set("endpoint", "http://127.0.0.1:${node.port}")
            set("token", "kmp_tok")
        }
        val app = AppState(scope, KamprStore(), prefs, null, NoPush())
        try {
            runBlocking { block(app, node) }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            app.close()
            node.stop()
        }
    }

    private suspend fun reconnect(app: AppState, node: StubNode) {
        val before = node.accepted.get()
        node.stop()
        until("the drop", timeoutMs = 30_000) { app.store.status.value !is ConnectionStatus.Live }
        node.start()
        until("the reconnect", timeoutMs = 30_000) { node.accepted.get() > before && app.store.status.value is ConnectionStatus.Live }
    }

    @Test
    fun aReconnectToTheSameNodeAsksItNothingAgain() = withPairedApp { app, node ->
        app.start()
        until("live") { app.store.status.value is ConnectionStatus.Live }
        until("the node to be described") { node.described() >= 1 }
        delay(500)
        val settled = node.described()

        reconnect(app, node)
        delay(1_000)
        assertEquals(settled, node.described(), "a reconnect to the same node fetched its description again")
    }

    @Test
    fun aNodeBackOnAnotherBuildIsDescribedAgain() = withPairedApp { app, node ->
        app.start()
        until("live") { app.store.status.value is ConnectionStatus.Live }
        until("the node to be described") { node.described() >= 1 }
        delay(500)
        val settled = node.described()

        node.greeting = HELLO.replace(""""build":"0.1.0"""", """"build":"0.1.1"""")
        reconnect(app, node)
        until("the new build to be described") { node.described() > settled }
    }
}
