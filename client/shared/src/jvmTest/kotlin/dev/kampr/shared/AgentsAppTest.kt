package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.wire.Decision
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
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val HUB = "01JHUB"

private fun hello(role: String) = """{"t":"hello","protocol":1,"node_id":"$HUB","node_name":"hub","build":"test",""" +
    """"role":"$role","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private fun frames(node: StubNode, t: String): List<JsonObject> = node.received
    .mapNotNull { runCatching { Wire.json.parseToJsonElement(it) as JsonObject }.getOrNull() }
    .filter { (it["t"] as? JsonPrimitive)?.content == t }

private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.content

// Over a real socket, because what each of these gets wrong is a frame that never leaves or
// leaves twice.
class AgentsAppTest {
    private fun live(role: String = "full", before: (AppState) -> Unit = {}, body: suspend (AppState, StubNode) -> Unit) {
        val node = StubNode(hello(role)).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush()).apply { go(Screen.Herd) }
        before(app)
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                body(app, node)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun installAsksTheNodeItWasPressedOnAndSaysHowItWent() {
        val acks = listOf(
            """"ok":true,"installed":true""" to "Installed",
            """"ok":true,"installed":false""" to "Already installed",
            """"ok":false,"code":"bad_request","message":"claude is not on this machine's PATH"""" to "claude is not on this machine's PATH",
        )
        for ((ack, said) in acks) {
            live { app, node ->
                val manage = AppManage(app)
                assertTrue(manage.installsMcp)
                manage.installMcp(HUB)
                until("the install") { frames(node, "manage").any { it.text("op") == "mcp.install" } }
                val sent = frames(node, "manage").single { it.text("op") == "mcp.install" }
                assertEquals(HUB, sent.text("node"))
                node.push("""{"t":"managed","op":"mcp.install",$ack,"rid":"${sent.text("rid")}"}""")
                until("the note") { app.note != null }
                assertEquals(said, app.note?.message)
                assertEquals(ack.contains("\"ok\":false"), app.note?.refused)
            }
        }
    }

    @Test
    fun aReadOnlyDeviceIsNotOfferedTheInstall() = live(role = "readonly") { app, _ ->
        assertFalse(AppManage(app).installsMcp)
    }

    // The tap can land before the socket is up; the answer goes once it is, and only once.
    @Test
    fun anApprovalLinkWithADecisionIsSentOnceConnected() = live(before = { it.followApproval("01A", Decision.Allow) }) { app, node ->
        until("the answer") { frames(node, "approve").isNotEmpty() }
        node.push("""{"t":"herd","nodes":[],"panes":[]}""")
        delay(200)
        val sent = frames(node, "approve").single()
        assertEquals("01A", sent.text("id"))
        assertEquals("allow", sent.text("decision"))
        assertEquals(Screen.Herd, app.screen)
    }

    @Test
    fun anApprovalLinkWithNoDecisionOpensAgents() = live { app, node ->
        app.followApproval("01A", null)
        assertEquals(Screen.Agents, app.screen)
        delay(200)
        assertEquals(emptyList(), frames(node, "approve"))
    }
}
