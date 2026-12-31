package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppScaffold
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AuthSurface
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.NoMosaic
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.action
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val PEER_PANE = "01JB/w1:p1"
private const val LOCAL_PANE = "01JA/w1:p1"
private const val MINTED = "https://5173-haymaker.kampr.oldug.com/_kampr/open?t=tkt"
private const val OPEN_PEER = "Open port 5173 on haymaker"

private fun hello(forward: Boolean) = """{"t":"hello","protocol":1,"node_id":"01JA","node_name":"comingclean","build":"test",""" +
    """"role":"full","caps":{"manage":true${if (forward) ",\"forward\":true" else ""}},"security":{"tier":0,"passkeys":false}}"""

private const val HERD_FRAME =
    """{"t":"herd","nodes":[{"id":"01JA","name":"comingclean","kind":"local"},""" +
        """{"id":"01JB","name":"haymaker","kind":"peer","addrs":["192.168.1.9"],"ports":[{"port":5173,"pid":7,"command":"vite","web":true},{"port":5432,"pid":8,"command":"postgres","web":false}]}],""" +
        """"panes":[{"id":"$PEER_PANE","node_id":"01JB","workspace":"web","ports":[5173]},""" +
        """{"id":"$LOCAL_PANE","node_id":"01JA","workspace":"kampr","ports":[8790]}]}"""

private class Browser : UriHandler {
    val opened = CopyOnWriteArrayList<String>()
    override fun openUri(uri: String) {
        opened += uri
    }
}

// A pane whose only content is a link, pressed the way the terminal and the transcript press one:
// through whatever `LocalUriHandler` is in scope where the surface is composed.
private class LinkSurfaces(private val link: String) : PaneSurfaces by BlankSurfaces {
    @Composable
    override fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier) {
        val uris = LocalUriHandler.current
        Box(modifier.action("the printed link", { uris.openUri(link) }))
    }
}

// Through the app's own scaffold against a real socket: a chip wired to nothing, or a link handler
// installed on one root and not another, would pass a test of the pieces.
@OptIn(ExperimentalTestApi::class)
class ForwardUiTest {
    private fun withApp(
        forward: Boolean = true,
        status: Int = 200,
        breakpoint: Breakpoint = Breakpoint.Portrait,
        surfaces: PaneSurfaces = BlankSurfaces,
        block: ComposeUiTest.(AppState, RecordingNode, Browser) -> Unit,
    ) {
        val node = RecordingNode { _, _ -> status to if (status == 200) """{"url":"$MINTED"}""" else "" }
        node.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val store = KamprStore()
        store.accept(Wire.decode(hello(forward)) ?: error("undecodable hello"))
        store.accept(Wire.decode(HERD_FRAME) ?: error("undecodable herd"))
        val prefs = MemoryPrefs()
        prefs.set("endpoint", node.base)
        prefs.set("token", "tok")
        prefs.set("sessions.view", "machines")
        val app = AppState(scope, store, prefs, null, NoPush())
        val browser = Browser()
        val size = if (breakpoint == Breakpoint.Desktop) 1400.dp to 900.dp else 411.dp to 914.dp
        try {
            runComposeUiTest {
                setContent {
                    CompositionLocalProvider(
                        LocalTokens provides phoneTokens(),
                        LocalSafeArea provides BARS,
                        LocalManage provides AppManage(app),
                        LocalUriHandler provides browser,
                    ) {
                        Box(Modifier.size(size.first, size.second)) {
                            AppScaffold(app, breakpoint, surfaces, NoMosaic, { 0.0 }, AUTH, ConnectionStatus.Live("full"), null)
                        }
                    }
                }
                block(app, node, browser)
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }

    private fun ComposeUiTest.pressThePort() {
        assertTrue(onAllNodesWithContentDescription(OPEN_PEER).fetchSemanticsNodes().isEmpty(), "the port is on the bar")
        onNodeWithContentDescription("Show pane actions").performClick()
        waitForIdle()
        onNodeWithContentDescription(OPEN_PEER).performScrollTo().performClick()
    }

    private fun ComposeUiTest.opened(browser: Browser, url: String) {
        runBlocking { until("the browser to open $url") { url in browser.opened } }
        waitForIdle()
    }

    @Test
    fun aPortInAPanesActionsOpensTheForwardTheNodeMintsForThatPanesMachine() {
        for (breakpoint in listOf(Breakpoint.Portrait, Breakpoint.Desktop)) {
            withApp(breakpoint = breakpoint) { app, node, browser ->
                app.openPane(PEER_PANE)
                waitForIdle()
                pressThePort()
                opened(browser, MINTED)
                val asked = node.asked.single { it.path == "/api/forward" }
                assertEquals("POST", asked.method, "$breakpoint")
                assertContains(asked.body, "\"node\":\"01JB\"")
                assertContains(asked.body, "\"port\":5173")
                assertEquals("Bearer tok", asked.headers["authorization"])
                assertEquals(listOf(MINTED), browser.opened.toList())
            }
        }
    }

    @Test
    fun aNodeThatServesNoForwardsIsOfferedNoPortAnywhere() = withApp(forward = false) { app, _, _ ->
        onNodeWithContentDescription("More for haymaker").performClick()
        waitForIdle()
        assertTrue(onAllNodesWithContentDescription(OPEN_PEER).fetchSemanticsNodes().isEmpty(), "the machine menu offered a port")
        onNodeWithContentDescription("Close the menu").performClick()
        app.openPane(PEER_PANE)
        waitForIdle()
        onNodeWithContentDescription("Show pane actions").performClick()
        waitForIdle()
        assertTrue(onAllNodesWithContentDescription(OPEN_PEER).fetchSemanticsNodes().isEmpty(), "the pane offered a port")
    }

    @Test
    fun theMachineMenuKeepsItsPortsOneStepDownWithTheirCommandsAndTheMachinesAddresses() = withApp { _, node, browser ->
        onNodeWithContentDescription("More for haymaker").performClick()
        waitForIdle()
        assertTrue(onAllNodesWithText("vite", substring = true).fetchSemanticsNodes().isEmpty(), "the ports are on the menu's first page")
        onNodeWithContentDescription("Ports and addresses on haymaker").performClick()
        waitForIdle()
        assertTrue(onAllNodesWithText("vite", substring = true).fetchSemanticsNodes().isNotEmpty(), "the port's command is not shown")
        assertTrue(onAllNodesWithText("192.168.1.9", substring = true).fetchSemanticsNodes().isNotEmpty(), "the address is not shown")
        assertTrue(onAllNodesWithText("postgres", substring = true).fetchSemanticsNodes().isEmpty(), "a port that is not HTTP was offered")
        onNodeWithContentDescription(OPEN_PEER).performClick()
        opened(browser, MINTED)
        assertEquals(1, node.asked.count { it.path == "/api/forward" })
    }

    @Test
    fun aMachineWithMorePortsThanTheWindowHoldsScrollsToItsLast() {
        val ports = (3000 until 3060).joinToString(",") { """{"port":$it}""" }
        val crowded = """{"t":"herd","nodes":[{"id":"01JA","name":"comingclean","kind":"local"},""" +
            """{"id":"01JB","name":"haymaker","kind":"peer","addrs":["192.168.1.9"],"ports":[$ports]}],"panes":[]}"""
        for (breakpoint in listOf(Breakpoint.Portrait, Breakpoint.Desktop)) {
            withApp(breakpoint = breakpoint) { app, _, _ ->
                app.store.accept(Wire.decode(crowded) ?: error("undecodable herd"))
                waitForIdle()
                onNodeWithContentDescription("More for haymaker").performClick()
                waitForIdle()
                onNodeWithContentDescription("Ports and addresses on haymaker").performClick()
                waitForIdle()
                onNodeWithContentDescription("Open port 3059 on haymaker").performScrollTo().assertIsDisplayed()
            }
        }
    }

    @Test
    fun aReadOnlyDeviceIsToldSoAndNothingOpens() = withApp(status = 403) { app, node, browser ->
        app.openPane(PEER_PANE)
        waitForIdle()
        pressThePort()
        runBlocking { until("the refusal") { onAllNodesWithText("read-only", substring = true).fetchSemanticsNodes().isNotEmpty() } }
        assertEquals(1, node.asked.count { it.path == "/api/forward" })
        assertTrue(browser.opened.isEmpty(), "a refused forward opened ${browser.opened}")
    }

    @Test
    fun aLocalhostLinkOpensThroughTheForwardOnlyWhenItWasPrintedOnAnotherMachine() {
        data class Case(val pane: String, val link: String, val forward: Boolean, val expected: String, val path: String?)
        val table = listOf(
            Case(PEER_PANE, "http://localhost:5173/src/App.tsx?a=%2F&b#L4", true, MINTED, "/src/App.tsx?a=%2F&b#L4"),
            Case(PEER_PANE, "http://127.0.0.1:5173", true, MINTED, "/"),
            Case(LOCAL_PANE, "https://192.168.1.9:5173/somedir", true, MINTED, "/somedir"),
            Case(PEER_PANE, "http://192.168.1.50:5173/", true, "http://192.168.1.50:5173/", null),
            Case(PEER_PANE, "https://example.com/docs", true, "https://example.com/docs", null),
            Case(PEER_PANE, "http://localhost:5173/", false, "http://localhost:5173/", null),
            Case(LOCAL_PANE, "http://localhost:8790/", true, "http://localhost:8790/", null),
        )
        for (case in table) {
            withApp(forward = case.forward, surfaces = LinkSurfaces(case.link)) { app, node, browser ->
                app.openPane(case.pane)
                waitForIdle()
                onNodeWithContentDescription("the printed link").performClick()
                opened(browser, case.expected)
                assertEquals(listOf(case.expected), browser.opened.toList(), "$case")
                val asked = node.asked.filter { it.path == "/api/forward" }.map { Json.parseToJsonElement(it.body) }
                val want = case.path?.let { Json.parseToJsonElement("""{"node":"01JB","port":5173,"path":"$it"}""") }
                assertEquals(listOfNotNull(want), asked, "$case")
            }
        }
    }
}

private val AUTH = AuthSurface(null, emptyList(), null, null, null, {}, {}, {}, {})
