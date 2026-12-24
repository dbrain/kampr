package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals

private const val HUB = "01JHUB"
private const val NOW = 1_766_491_200L

private const val HELLO_FRAME = """{"t":"hello","protocol":1,"node_id":"$HUB","node_name":"hub","build":"test","role":"full","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private const val HERD_FRAME = """{"t":"herd","nodes":[{"id":"$HUB","name":"hub","kind":"local","ops":["away.digest"]}],""" +
    """"panes":[{"id":"$HUB/w1:p1","node_id":"$HUB","agent":"claude","agent_status":"idle"}]}"""

private fun asks(node: StubNode): List<JsonObject> = node.received
    .mapNotNull { runCatching { Wire.json.parseToJsonElement(it) as JsonObject }.getOrNull() }
    .filter { (it["op"] as? JsonPrimitive)?.content == "away.digest" }

class AwayAppTest {
    private suspend fun until(what: String, met: () -> Boolean) {
        repeat(200) {
            if (met()) return
            delay(25)
        }
        error("$what never happened")
    }

    @Test
    fun theScreenAsksTheNodeAndAPaneOpenedOffItLeadsBackToIt() {
        val node = StubNode(HELLO_FRAME).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush()).apply {
            compact = true
            go(Screen.Herd)
        }
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                node.push(HERD_FRAME)
                until("the herd") { app.store.herd.value.panes.isNotEmpty() }
                app.openAway(NOW * 1000.0)
                assertEquals(Screen.Away, app.screen)
                until("the ask") { asks(node).isNotEmpty() }
                val rid = asks(node).single()["rid"]
                node.push("""{"t":"managed","op":"away.digest","ok":true,"rid":$rid,"agents":[{"pane":"$HUB/w1:p1","state":"finished","did":"Fixed."}]}""")
                until("the answer") { app.away.agents.singleOrNull()?.did == "Fixed." }
                app.openPane("$HUB/w1:p1")
                assertEquals(Screen.Away, (app.screen as Screen.Pane).from)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }
}
