package dev.kampr.shared

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AskWhileShown
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals

private const val HUB = "01JHUB"
private const val URL = "https://github.com/a/b/pull/1"

private fun hello(role: String, caps: String) = """{"t":"hello","protocol":1,"node_id":"$HUB","node_name":"hub","build":"test","role":"$role","caps":$caps,"security":{"tier":0,"passkeys":false}}"""

private fun StubNode.asks(op: String): List<JsonObject> = received
    .mapNotNull { runCatching { Wire.json.parseToJsonElement(it) as JsonObject }.getOrNull() }
    .filter { (it["op"] as? JsonPrimitive)?.content == op }

@OptIn(ExperimentalTestApi::class)
class PullsAppTest {
    private fun connected(role: String = "full", caps: String = """{"manage":true,"prs.list":true}""", act: suspend (AppState, StubNode) -> Unit) {
        val node = StubNode(hello(role, caps)).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                act(app, node)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }

    private suspend fun AppState.told(node: StubNode) {
        pulls.ask()
        until("the ask") { node.asks("prs.list").isNotEmpty() }
        val ask = node.asks("prs.list").single()
        assertEquals(JsonPrimitive(HUB), ask["node"])
        node.push("""{"t":"managed","op":"prs.list","ok":true,"rid":${ask["rid"]},"pulls":{"at":5,"prs":[{"url":"$URL","group":"needs","loud":true}]}}""")
        until("the answer") { pulls.pulls?.prs?.size == 1 }
    }

    @Test
    fun theHubAnswersAndHearsWhatWasOpened() = connected { app, node ->
        app.told(node)
        app.pulls.see(app.pulls.pulls!!.prs.single())
        until("the mark") { node.asks("prs.seen").isNotEmpty() }
        app.pulls.ask()
        node.stop()
        until("the drop") { app.pulls.failed != null }
        assertEquals(1, app.pulls.pulls?.prs?.size)
    }

    private fun StubNode.watches(): List<String> = received
        .mapNotNull { (Wire.json.parseToJsonElement(it) as? JsonObject)?.get("t") as? JsonPrimitive }
        .map { it.content }
        .filter { it.startsWith("prs.") }

    @Test
    fun theHubPushesTheListWhileSomebodyCanSeeIt() = connected(caps = """{"manage":true,"prs.list":true,"prs.watch":true}""") { app, node ->
        until("the watch") { node.watches() == listOf("prs.watch") }
        assertEquals(false, app.pullsListed)
        node.push("""{"t":"prs","pulls":{"at":5,"prs":[{"url":"$URL","group":"needs","loud":true}],"accounts":[]}}""")
        until("the list") { app.pulls.pulls?.prs?.size == 1 }
        assertEquals(false, app.pullsListed, "no machine is logged in")
        node.push("""{"t":"prs","pulls":{"at":6,"prs":[],"accounts":[{"host":"github.com","login":"dana"}]}}""")
        until("the login") { app.pullsListed }

        suspend fun then(what: String, vararg said: String, does: () -> Unit) {
            val before = node.watches().size
            does()
            until(what) { node.watches().drop(before) == said.toList() }
        }
        then("a hidden app", "prs.unwatch") { app.store.looked(false) }
        then("coming back", "prs.watch") { app.store.looked(true) }
        then("turned off", "prs.unwatch") { app.putPullsBeside(false) }
        assertEquals(false, app.pullsListed)
        then("the page itself", "prs.watch") { app.pullsPage(true) }
        then("leaving it", "prs.unwatch") { app.pullsPage(false) }
    }

    @Test
    fun aReadOnlyDeviceListsAndSaysNothing() = connected(role = "readonly") { app, node ->
        assertEquals(true, app.listsPulls)
        app.told(node)
        app.pulls.see(app.pulls.pulls!!.prs.single())
        assertEquals(true, app.pulls.pulls!!.prs.single().loud)
        app.pulls.ask()
        until("the second ask") { node.asks("prs.list").size == 2 }
        assertEquals(emptyList(), node.asks("prs.seen"))
    }

    @Test
    fun onlyANodeThatSaysSoIsAsked() {
        for (caps in listOf("""{"manage":true}""", """{"prs.list":true}""")) connected(caps = caps) { app, _ -> assertEquals(false, app.listsPulls, caps) }
        for ((caps, offered) in listOf("""{"manage":true,"prs.one":true}""" to true, """{"manage":true,"prs.list":true}""" to false, """{"prs.one":true}""" to false)) {
            connected(caps = caps) { app, _ -> assertEquals(offered, app.branchPulls.offered, caps) }
        }
        connected { app, node ->
            app.told(node)
            assertEquals(emptyList(), node.watches().filter { it == "prs.watch" })
        }
    }

    @Test
    fun closingLeadsWhereItWasOpenedFromAndNeverRoundInACircle() {
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        val pane = Screen.Pane("n/p", PaneView.Terminal)
        app.go(pane)
        app.openPulls()
        app.openPulls()
        assertEquals(Screen.Pulls, app.screen)
        app.closePulls()
        assertEquals(pane, app.screen)
        app.openAway(0.0)
        app.openPulls()
        app.openAway(0.0)
        app.closeAway()
        assertEquals(pane, app.screen)
        app.openPulls()
        app.openPane("n/q")
        assertEquals(Screen.Pulls, (app.screen as Screen.Pane).from)
        app.back()
        assertEquals(Screen.Pulls, app.screen)
        app.openPane("n/q")
        app.openPulls()
        app.closePulls()
        assertEquals(Screen.Herd, (app.screen as Screen.Pane).from, "the page never closes into what it opened")
        scope.cancel()
    }

    @Test
    fun itIsAskedForEveryTwoMinutesWhileShownAndNotOtherwise() = runComposeUiTest {
        mainClock.autoAdvance = false
        var shown by mutableStateOf(true)
        var composed by mutableStateOf(true)
        var asks = 0
        setContent { if (composed) AskWhileShown(shown) { asks++ } }
        fun after(ms: Long): Int {
            mainClock.advanceTimeBy(ms)
            return asks
        }
        assertEquals(1, after(1_000))
        assertEquals(1, after(110_000))
        assertEquals(2, after(10_000))
        shown = false
        assertEquals(2, after(600_000))
        shown = true
        assertEquals(3, after(1_000))
        composed = false
        assertEquals(3, after(600_000))
    }
}
