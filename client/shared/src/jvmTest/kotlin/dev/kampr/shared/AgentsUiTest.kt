package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.AgentGrant
import dev.kampr.shared.net.AuditEntry
import dev.kampr.shared.net.DeviceRecord
import dev.kampr.shared.net.GrantMode
import dev.kampr.shared.net.GrantRule
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AgentsActions
import dev.kampr.shared.ui.AgentsBoard
import dev.kampr.shared.ui.AgentsScreen
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppScaffold
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.ApprovalNotice
import dev.kampr.shared.ui.Asks
import dev.kampr.shared.ui.AuthSurface
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.HerdLandscape
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.MCP_ADD
import dev.kampr.shared.ui.ManageIo
import dev.kampr.shared.ui.MenuAnchor
import dev.kampr.shared.ui.NoMosaic
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NODE = "01JHUB"

private const val HERD_FRAME = """{"t":"herd","nodes":[{"id":"$NODE","name":"comingclean","kind":"local","online":true}],"panes":[]}"""

private val HERD: Herd = (Wire.decode(HERD_FRAME) as ServerMsg.Herd).let { Herd(it.nodes, it.panes, known = true) }

private val ASK = (Wire.decode(approvalsFrame(approvalJson("01A"))) as ServerMsg.Approvals).items

private fun hello(role: String) = """{"t":"hello","protocol":1,"node_id":"$NODE","node_name":"comingclean","build":"test",""" +
    """"role":"$role","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private val GRANT = AgentGrant(
    DeviceRecord("01JDEV", "Claude on dev", role = "agent", lastSeenAt = 1_799_999_000),
    mode = "ask_new",
    rules = listOf(
        GrantRule("r1", "start", NODE, "~/dev/kampr"),
        GrantRule("r2", "input", NODE),
        GrantRule("r3", "read", NODE, "~/logs"),
        GrantRule("r4", "write", NODE, "~/site"),
        GrantRule("r5", "manage", NODE, "~/dev/kob"),
        GrantRule("r6", "manage", NODE),
    ),
)

private class Installing(override val installsMcp: Boolean) : ManageIo {
    val installed = mutableListOf<String>()
    override val enabled: Boolean get() = true
    override fun openNew(paneId: String?) = Unit
    override fun openActions(paneId: String) = Unit
    override fun openMenu(paneId: String, at: MenuAnchor?) = Unit
    override fun installMcp(nodeId: String) {
        installed += nodeId
    }
}

private val AUTH = AuthSurface(null, emptyList(), null, null, null, {}, {}, {}, {})

@OptIn(ExperimentalTestApi::class)
class AgentsUiTest {
    private fun ComposeUiTest.shows(text: String) = onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    @Test
    fun everyNeedsYouListCarriesTheAskAndItsThreeAnswers() {
        for (layout in listOf("portrait", "landscape", "sidebar")) {
            runComposeUiTest {
                val said = mutableListOf<Pair<String, Decision>>()
                val asks = Asks(ASK, HERD.nodes) { id, decision -> said += id to decision }
                setContent {
                    CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                        Box(Modifier.size(900.dp, 1400.dp)) {
                            val live = ConnectionStatus.Live("full")
                            when (layout) {
                                "portrait" -> HerdPortrait(HERD, live, { 0.0 }, { null }, emptyList(), {}, null, asks = asks)
                                "landscape" -> HerdLandscape(HERD, live, { 0.0 }, { null }, emptyList(), {}, null, asks = asks)
                                else -> HerdSidebar(HERD, live, { 0.0 }, { null }, emptyList(), null, "d", "d", {}, {}, asks = asks)
                            }
                        }
                    }
                }
                assertTrue(shows("Claude on dev"), layout)
                assertTrue(shows("cargo test"), layout)
                assertTrue(shows("comingclean · ~/dev"), "$layout names the machine, not its id")
                onNodeWithContentDescription("Allow Claude on dev: cargo test").performClick()
                onNodeWithContentDescription("Always allow", substring = true).performClick()
                onNodeWithContentDescription("Deny Claude on dev: cargo test").performClick()
                assertEquals(listOf("01A" to Decision.Allow, "01A" to Decision.Always, "01A" to Decision.Deny), said, layout)
            }
        }
    }

    @Test
    fun aCopyBetweenTwoMachinesNamesBothPlacesAndAlwaysCoversBoth() = runComposeUiTest {
        val summary = "copy ~/logs (4.2 MB) from comingclean to ~/site on pleader"
        val copy = """{"id":"01C","grant":"Claude on dev","action":"write","node":"01JPEER","cwd":"~/site","summary":"$summary",""" +
            """"state":"pending","at":1,"expires_at":2,"also":{"action":"read","node":"$NODE","cwd":"~/logs"}}"""
        val ask = (Wire.decode(approvalsFrame(copy)) as ServerMsg.Approvals).items.single()
        val nodes = HERD.nodes + HERD.nodes.single().copy(id = "01JPEER", name = "pleader")
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) { ApprovalNotice(ask, nodes, compact = false) {} }
        }
        assertTrue(shows(summary))
        assertTrue(shows("Write files · pleader · ~/site, and read comingclean · ~/logs"))
        onNodeWithContentDescription("Always allow Claude on dev to write pleader · ~/site and read comingclean · ~/logs").assertExists()
    }

    // Through the app's own scaffold, so a list that is decoded and never handed to the herd fails.
    @Test
    fun theHerdShowsAnArrivedAskToAFullDeviceAndNotToAReadOnlyOne() {
        for ((role, shown) in listOf("full" to true, "readonly" to false)) {
            val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
            val store = KamprStore()
            store.accept(Wire.decode(hello(role))!!)
            store.accept(Wire.decode(HERD_FRAME)!!)
            store.accept(Wire.decode(approvalsFrame(approvalJson("01A")))!!)
            val prefs = MemoryPrefs().apply {
                set("endpoint", "http://127.0.0.1:8790")
                set("token", "tok")
            }
            val app = AppState(scope, store, prefs, null)
            try {
                runComposeUiTest {
                    setContent {
                        CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalSafeArea provides BARS, LocalManage provides AppManage(app)) {
                            Box(Modifier.size(411.dp, 914.dp)) {
                                AppScaffold(app, Breakpoint.Portrait, BlankSurfaces, NoMosaic, { 0.0 }, AUTH, ConnectionStatus.Live(role), null)
                            }
                        }
                    }
                    assertEquals(shown, shows("cargo test"), role)
                    assertEquals(shown, onAllNodesWithContentDescription("Allow Claude on dev: cargo test").fetchSemanticsNodes().isNotEmpty(), role)
                }
            } finally {
                scope.cancel()
            }
        }
    }

    @Test
    fun aGrantShowsItsModeItsRulesAndWhatItDid() = runComposeUiTest {
        val modes = mutableListOf<GrantMode>()
        val removed = mutableListOf<String>()
        val revoked = mutableListOf<String>()
        val board = AgentsBoard(
            listOf(GRANT),
            mapOf("01JDEV" to listOf(AuditEntry("2027-01-15T08:00:00Z", "manage", detail = "fleet.run cargo test"))),
            ASK,
            HERD.nodes,
        )
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                AgentsScreen(
                    board,
                    1_800_000_000_000.0,
                    AgentsActions({}, { _, mode -> modes += mode }, { _, rule -> removed += rule }, { revoked += it }, { _, _ -> }),
                )
            }
        }
        onNodeWithContentDescription("Ask for new places", substring = true).assertIsSelected()
        onNodeWithContentDescription("Allow everything", substring = true).assertIsNotSelected()
        assertTrue(shows("Run in ~/dev/kampr on comingclean"))
        assertTrue(shows("Type into panes on comingclean"))
        assertTrue(shows("Read ~/logs on comingclean"))
        assertTrue(shows("Write ~/site on comingclean"))
        assertTrue(shows("Change ~/dev/kob on comingclean"))
        assertTrue(shows("Change things on comingclean"))
        assertTrue(shows("fleet.run cargo test"))
        assertTrue(shows("cargo test"), "the grant's own waiting ask is not on its card")
        onNodeWithContentDescription("Look only", substring = true).performClick()
        onNodeWithContentDescription("Remove rule: Run in ~/dev/kampr on comingclean").performClick()
        onNodeWithText("Revoke").performClick()
        onNodeWithText("Revoke it").performClick()
        assertEquals(listOf(GrantMode.ReadOnly), modes)
        assertEquals(listOf("r1"), removed)
        assertEquals(listOf("01JDEV"), revoked)
    }

    @Test
    fun withNoGrantsItSaysHowToMakeOne() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                AgentsScreen(AgentsBoard(emptyList(), emptyMap(), emptyList(), HERD.nodes), 0.0, AgentsActions({}, { _, _ -> }, { _, _ -> }, {}, { _, _ -> }))
            }
        }
        onNodeWithText(MCP_ADD).assertExists()
    }

    @Test
    fun aMachinesMenuInstallsKamprMcpOnThatMachineOnlyForAFullDevice() {
        for (offered in listOf(true, false)) {
            runComposeUiTest {
                val manage = Installing(offered)
                setContent {
                    CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalManage provides manage) {
                        Box(Modifier.size(411.dp, 914.dp)) {
                            HerdPortrait(HERD, ConnectionStatus.Live("full"), { 0.0 }, { null }, emptyList(), {}, null)
                        }
                    }
                }
                onNodeWithContentDescription("More for comingclean").performClick()
                waitForIdle()
                val row = onAllNodesWithContentDescription("Install Kampr MCP into Claude on comingclean")
                assertEquals(offered, row.fetchSemanticsNodes().isNotEmpty())
                if (offered) {
                    row[0].performClick()
                    assertEquals(listOf(NODE), manage.installed)
                }
            }
        }
    }
}
