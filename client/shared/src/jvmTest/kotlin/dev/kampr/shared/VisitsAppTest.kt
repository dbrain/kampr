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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val NODE = "01JHUB"
private const val ONE = "$NODE/w1:p1"
private const val TWO = "$NODE/w1:p2"

private fun hello(role: String, keeps: Boolean) = """{"t":"hello","protocol":1,"node_id":"$NODE","node_name":"hub","build":"test","role":"$role","caps":{"manage":true${if (keeps) ",\"herd.visits\":true" else ""}},"security":{"tier":0,"passkeys":false}}"""

private fun row(id: String) = """{"id":"$id","node_id":"$NODE","agent":"claude","agent_status":"idle","created_unix":5}"""

private val HERD_FRAME = """{"t":"herd","nodes":[{"id":"$NODE","name":"hub","kind":"local"}],"panes":[${row(ONE)},${row(TWO)}]}"""

private fun StubNode.visits(): List<String> = received
    .mapNotNull { runCatching { Wire.json.parseToJsonElement(it) as JsonObject }.getOrNull() }
    .filter { (it["op"] as? JsonPrimitive)?.content == "herd.visit" }
    .map { (it["at"] as JsonPrimitive).content }

class VisitsAppTest {
    private suspend fun until(what: String, met: () -> Boolean) {
        repeat(200) {
            if (met()) return
            delay(25)
        }
        error("$what never happened")
    }

    private fun connected(role: String = "full", keeps: Boolean = true, body: suspend (AppState, StubNode) -> Unit) {
        val node = StubNode(hello(role, keeps)).apply { start() }
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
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
                body(app, node)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun openingLeavingFocusingAndPuttingAwayAreEachAVisit() = connected { app, node ->
        app.openPane(ONE)
        app.back()
        until("opening and leaving") { node.visits() == listOf(ONE, ONE) }
        app.go(Screen.Mosaic)
        app.showing(listOf(ONE, TWO), ONE)
        app.showing(listOf(ONE, TWO), TWO)
        until("the wall") { node.visits().drop(2) == listOf(ONE, ONE, TWO) }
        app.store.looked(false)
        until("putting it away") { node.visits().drop(5) == listOf(TWO) }
    }

    @Test
    fun aDeviceThatMayNotWriteAndAHubThatKeepsNoneAreToldNothingAndTheListStillKnows() {
        for ((role, keeps) in listOf("readonly" to true, "full" to false)) {
            connected(role, keeps) { app, node ->
                app.openPane(TWO)
                app.openPane(ONE)
                until("the watch") { node.received.any { ONE in it } }
                delay(100)
                assertEquals(emptyList(), node.visits(), "$role, $keeps")
                assertEquals(listOf(TWO), app.sessions.sections.regulars, "$role, $keeps")
            }
        }
    }

    @Test
    fun whatTheHubHeardElsewhereReachesTheListAndItsAnswerReachesNoSheet() = connected { app, node ->
        node.push("""{"t":"visits","at":{"$TWO":1766491200,"$ONE":1766419200},"rests":[[1766422800,1766491200]]}""")
        until("the hub's visits and rests") { app.sessions.sections.regulars == listOf(ONE, TWO) }
        node.push("""{"t":"managed","op":"herd.visit","ok":true}""")
        node.push("""{"t":"visits","at":{"$ONE":1766491201}}""")
        delay(200)
        assertNull(app.store.managed.value)
    }
}
