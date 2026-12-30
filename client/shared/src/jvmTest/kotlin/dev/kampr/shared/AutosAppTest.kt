package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.draftOf
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppScaffold
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AuthSurface
import dev.kampr.shared.ui.AutoThingRoute
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.DeepLink
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.ManageLayer
import dev.kampr.shared.ui.NoMosaic
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.PullsRoute
import dev.kampr.shared.ui.RuleEditorRoute
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.ui.Sheet
import dev.kampr.shared.ui.screenNamed
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlin.test.Test
import kotlin.test.assertEquals

private fun hello(role: String = "full", caps: String = """{"manage":true,"autos":true,"prs.list":true}""") = """{"t":"hello","protocol":1,"node_id":"H","node_name":"hub","build":"test","role":"$role","caps":$caps,"security":{"tier":0,"passkeys":false}}"""

private const val HERD = """{"t":"herd","nodes":[{"id":"H","name":"hub","kind":"local","online":true,"native":true,"docker":true,"claude":true,"containers":[{"id":"c0ffee","name":"redis","image":"redis:8","state":"running"}]}],
"panes":[{"id":"H/n:1","node_id":"H","provider":"native","label":"shell"},{"id":"H/c:1","node_id":"H","agent":"claude","label":"headless","converses":true},{"id":"H/n:2","node_id":"H","provider":"native","agent":"claude","label":"reviewer","converses":true}]}"""

private const val PULLED = """{"node":"H","pulls":{"at":5,"prs":[{"url":"$KLAXON","repo":"megaport/klaxon","number":228,"title":"OSPF","group":"needs"}]}}"""

private const val EVERY = "Automate something about"

private fun StubNode.asked(op: String): List<JsonObject> = received
    .mapNotNull { runCatching { Wire.json.parseToJsonElement(it) as JsonObject }.getOrNull() }
    .filter { (it["op"] as? JsonPrimitive)?.content == op }

@OptIn(ExperimentalTestApi::class)
class AutosAppTest {
    private fun app(greeting: String, block: (AppState) -> Unit) {
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs().apply { set("pulls.told", PULLED) }, null, NoPush())
        app.store.accept(Wire.decode(greeting)!!)
        app.store.accept(Wire.decode(HERD)!!)
        try {
            block(app)
        } finally {
            scope.cancel()
        }
    }

    private class Entry(val name: String, val key: String, val from: Screen, val open: ComposeUiTest.(AppState) -> Unit)

    private val entries = listOf(
        Entry("a session", "H/n:1", Screen.Pane("H/n:1", PaneView.Terminal)) { it.openSheet(Sheet.Actions("H/n:1")) },
        Entry("a Claude with no terminal", "H/c:1", Screen.Pane("H/c:1", PaneView.Conversation)) { it.openSheet(Sheet.Actions("H/c:1")) },
        Entry("a container", "H/docker:redis", Screen.Herd) { it.openContainer("H", "c0ffee") },
        Entry("a machine", "H", Screen.Herd) { onNodeWithContentDescription("More for hub").performClick() },
        Entry("a pull request", KLAXON, Screen.Pulls) { onNodeWithContentDescription("More about megaport/klaxon#228").performClick() },
        Entry("a session in the list", "H/n:1", Screen.Herd) { it.openSheet(Sheet.Menu("H/n:1", null)) },
    )

    private fun ComposeUiTest.shows(app: AppState) = setContent {
        val herd by app.store.herd.collectAsState()
        CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalManage provides AppManage(app), LocalConnectionStatus provides ConnectionStatus.Live("full")) {
            Box(Modifier.size(420.dp, 900.dp)) {
                if (app.screen == Screen.Pulls) PullsRoute(app, herd, 0.0) else HerdPortrait(herd, ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, {})
                ManageLayer(app, herd, Breakpoint.Portrait)
            }
        }
    }

    @Test
    fun everyThingLeadsToWhatIsDoneAboutItAndBack() {
        for (entry in entries) {
            app(hello()) { app ->
                app.go(entry.from)
                runComposeUiTest {
                    shows(app)
                    entry.open(this, app)
                    waitForIdle()
                    onNode(hasContentDescription(EVERY, substring = true)).performClick()
                    waitForIdle()
                }
                assertEquals(Screen.Automate(entry.key, entry.from), app.screen, entry.name)
                assertEquals(null, app.sheet, entry.name)
            }
        }
    }

    @Test
    fun onlyAFullDeviceOnAHubThatKeepsThemIsOffered() {
        for (greeting in listOf(hello(role = "readonly"), hello(role = "agent"), hello(caps = """{"manage":true,"prs.list":true}"""))) {
            for (entry in entries) {
                app(greeting) { app ->
                    app.go(entry.from)
                    runComposeUiTest {
                        shows(app)
                        val _ = runCatching { entry.open(this, app) }
                        waitForIdle()
                        assertEquals(0, onAllNodes(hasContentDescription(EVERY, substring = true)).fetchSemanticsNodes().size, "${entry.name} $greeting")
                    }
                }
            }
        }
    }

    @Test
    fun theThingsPageAsksAboutItAndTheEditorPicksFromTheOpenAgents() {
        val node = StubNode(hello()).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                node.push(HERD)
                until("the herd") { app.store.herd.value.panes.size == 3 }
            }
            app.go(Screen.Pulls)
            app.automate(KLAXON)
            val listed = Wire.json.encodeToString(AUTOS)
            runComposeUiTest {
                setContent {
                    val herd by app.store.herd.collectAsState()
                    CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalConnectionStatus provides ConnectionStatus.Live("full")) {
                        Box(Modifier.size(420.dp, 900.dp)) {
                            when (val screen = app.screen) {
                                is Screen.Automate -> AutoThingRoute(app, screen, herd, 0.0, Breakpoint.Portrait)
                                is Screen.RuleEditor -> RuleEditorRoute(app, screen, herd, 0.0, Breakpoint.Portrait)
                                else -> Unit
                            }
                        }
                    }
                }
                waitForIdle()
                runBlocking {
                    until("the asks") { node.asked("auto.about").isNotEmpty() && node.asked("auto.list").isNotEmpty() }
                    assertEquals(JsonPrimitive(KLAXON), node.asked("auto.about").last()["key"])
                    node.push("""{"t":"managed","op":"auto.list","ok":true,"rid":${node.asked("auto.list").last()["rid"]},"autos":$listed}""")
                    node.push("""{"t":"managed","op":"auto.about","ok":true,"rid":${node.asked("auto.about").last()["rid"]},"about":{"source":"pr","title":"klaxon#228","fields":{"url":"$KLAXON","repo":"megaport/klaxon"},"rules":[]}}""")
                    until("the answers") { app.autos.autos != null && app.autos.thing?.about != null }
                }
                waitForIdle()
                onNodeWithContentDescription("When it has new commits, prompt an agent").performClick()
                waitForIdle()
                assertEquals(Screen.RuleEditor(Screen.Automate(KLAXON, Screen.Pulls)), app.screen)
                onNodeWithContentDescription("Choose the session to prompt").performScrollTo().performClick()
                waitForIdle()
                assertEquals(0, onAllNodes(hasContentDescription("Choose shell", substring = true)).fetchSemanticsNodes().size, "a shell has nobody to prompt")
                onNode(hasContentDescription("Choose reviewer", substring = true).or(hasContentDescription("Choose claude", substring = true).and(hasContentDescription("reviewer", substring = true)))).performClick()
                waitForIdle()
                onNodeWithContentDescription("Save this automation").performScrollTo().performClick()
                runBlocking { until("the rule") { node.asked("auto.set").isNotEmpty() } }
                val rule = node.asked("auto.set").single()["rule"]!!.jsonObject
                assertEquals("""["pr.pushed"]""", rule["on"].toString())
                assertEquals("""[{"act":"prompt","pane":"H/n:2","text":"{url} has new commits. Review what changed."}]""", rule["do"].toString())
                assertEquals("true \"$KLAXON\"", "${rule["once"]} ${rule["about"]}")
                node.push("""{"t":"managed","op":"auto.set","ok":true,"id":"R9","rid":${node.asked("auto.set").single()["rid"]}}""")
                runBlocking { until("the page to be left") { app.screen == Screen.Automate(KLAXON, Screen.Pulls) } }
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun leavingARuleNeverLeadsRoundInACircle() = app(hello()) { app ->
        app.go(Screen.Herd)
        app.openPulls()
        app.automate(KLAXON)
        app.editRule(draftOf(REVIEW))
        app.openPulls()
        assertEquals(Screen.Pulls, app.screen)
        app.closePulls()
        assertEquals(Screen.Herd, app.screen)
        app.go(Screen.Fleet)
        app.automate("H")
        app.automate("c0ffee")
        assertEquals(Screen.Automate("c0ffee", Screen.Fleet), app.screen)
        app.openAway(0.0)
        app.closeAway()
        assertEquals(Screen.Fleet, app.screen)
    }

    @Test
    fun aLinkOpensThePagesAndSettingsLeadsToEachOnlyWhereTheHubHasIt() {
        for ((link, title) in listOf("automations" to "Automations", "pulls" to "Pull requests")) {
            app(hello()) { app -> runComposeUiTest { scaffold(app, DeepLink(screen = link)) { onAllNodes(hasText(title))[0].assertExists(link) } } }
        }
        val greetings = listOf(hello() to 1, hello(role = "readonly") to 1, hello(caps = """{"manage":true}""") to 0)
        val pages = listOf("Automations — what starts by itself" to Screen.Automations, "Pull requests — yours, and the ones waiting on you" to Screen.Pulls)
        for ((greeting, rows) in greetings) {
            for ((label, page) in pages) {
                app(greeting) { app ->
                    app.go(Screen.Setup)
                    runComposeUiTest {
                        scaffold(app, null) {
                            val row = onAllNodes(hasContentDescription(label))
                            assertEquals(rows, row.fetchSemanticsNodes().size, greeting)
                            if (rows == 0) return@scaffold
                            row[0].performScrollTo().performClick()
                            waitForIdle()
                            assertEquals(page, app.screen)
                        }
                    }
                }
            }
        }
    }

    private fun ComposeUiTest.scaffold(app: AppState, link: DeepLink?, then: ComposeUiTest.() -> Unit) {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(411.dp, 914.dp)) { AppScaffold(app, Breakpoint.Portrait, BlankSurfaces, NoMosaic, { 0.0 }, AuthSurface(null, emptyList(), null, null, null, {}, {}, {}, {}), ConnectionStatus.Live("full"), link) }
            }
        }
        waitForIdle()
        then()
    }

    @Test
    fun aLinkNamesTheScreensANotificationOpens() {
        val table = listOf("automations" to Screen.Automations, "pulls" to Screen.Pulls, "agents" to Screen.Agents, "nowhere" to null, null to null)
        for ((name, screen) in table) assertEquals(screen, screenNamed(name), name)
    }
}
