package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Filter
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.parseTerms
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.wire.ContainerInfo
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private fun hello(offered: Boolean) = """{"t":"hello","protocol":1,"node_id":"m","node_name":"mike","build":"test","role":"full",""" +
    """"caps":{"manage":true,"herd.tags":$offered},"security":{"tier":0,"passkeys":false}}"""

private const val TAGGED_HERD =
    """{"t":"herd","panes":[],"nodes":[{"id":"a","name":"alpha","kind":"peer","online":true,"tags":["work"]},""" +
        """{"id":"m","name":"mike","kind":"local","online":true}]}"""

private val OFFICE = NodeInfo("o", "office", tags = listOf("work"), containers = listOf(ContainerInfo("c1", "redis", state = "running")))
private val HOME = NodeInfo("h", "home")
private val TAG_HERD = Herd(
    nodes = listOf(OFFICE, HOME),
    panes = listOf(
        PaneInfo("o/w1:p1", OFFICE.id),
        PaneInfo("h/w1:p1", HOME.id),
        PaneInfo("h/w1:p2", HOME.id, tags = listOf("work")),
    ),
    known = true,
)

@OptIn(ExperimentalTestApi::class)
class MachineTagsTest {
    @Test
    fun aMachinesTagIsEverySessionOnItsAndExcludingItTakesTheMachineAway() {
        val table = listOf(
            "#work" to (listOf("o", "h") to listOf("o/w1:p1", "h/w1:p2")),
            "-#work" to (listOf("h") to listOf("h/w1:p1")),
            "#work @home" to (listOf("h") to listOf("h/w1:p2")),
            "#work is:docker" to (listOf("o") to emptyList()),
        )
        for ((query, want) in table) {
            val herd = TAG_HERD.filtered(Filter(parseTerms(query)!!), emptyList())
            assertEquals(want.first, herd.nodes.map { it.id }, query)
            assertEquals(want.second, herd.panes.map { it.id }, query)
        }
        assertEquals(listOf("c1"), TAG_HERD.filtered(Filter(parseTerms("#work")!!), emptyList()).nodes.first().containers.map { it.id })
    }

    @Test
    fun theMenuOffersTagsOnlyWhereTheHubKeepsThem() {
        for (offered in listOf(true, false)) {
            withApp(offered) { app, _ ->
                open("alpha")
                assertEquals(if (offered) 1 else 0, count("Tags on alpha"), "offered=$offered")
                if (offered) assertTrue(onAllNodesWithText("#work", substring = true).fetchSemanticsNodes().isNotEmpty(), "the machine's tags are not shown")
            }
        }
    }

    @Test
    fun savingTheTagsSendsThemForTheMachineToItsHub() = withApp(true) { _, stub ->
        open("alpha")
        onNodeWithContentDescription("Tags on alpha").performClick()
        waitForIdle()
        val field = onNodeWithContentDescription("Tags for this machine, separated by spaces")
        field.performTextClearance()
        field.performTextInput("work GPU")
        onNodeWithContentDescription("Save these tags").performClick()
        runBlocking { until("the tags") { stub.received.any { "herd.tags" in it } } }
        val sent = stub.received.single { "herd.tags" in it }
        assertTrue(""""node":"a"""" in sent && """"tags":["work","gpu"]""" in sent, sent)
        waitForIdle()
        assertEquals(0, count("Save these tags"), "the page stayed open")
    }

    private fun withApp(offered: Boolean, block: ComposeUiTest.(AppState, StubNode) -> Unit) {
        val stub = StubNode(hello(offered)).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${stub.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                stub.push(TAGGED_HERD)
                until("the herd") { app.store.herd.value.nodes.size == 2 }
            }
            runComposeUiTest {
                setContent {
                    val herd by app.store.herd.collectAsState()
                    CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalManage provides AppManage(app)) {
                        Box(Modifier.size(420.dp, 900.dp)) { HerdPortrait(herd, ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), {}, null) }
                    }
                }
                block(app, stub)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            stub.stop()
        }
    }

    private fun ComposeUiTest.open(name: String) {
        onNodeWithContentDescription("More for $name").performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.count(label: String) = onAllNodesWithContentDescription(label).fetchSemanticsNodes().size
}
