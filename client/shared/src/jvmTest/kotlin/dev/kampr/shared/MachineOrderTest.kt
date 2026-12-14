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
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.moved
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.paletteItems
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private fun node(id: String, name: String, kind: String = "peer", order: Int? = null, parent: String? = null) = NodeInfo(id = id, name = name, kind = kind, order = order, parent = parent)

private val MIKE = node("m", "mike", "local")
private val ALPHA = node("a", "alpha")
private val ZULU = node("z", "zulu")
private val BOXED = node("a-c-1", "aaa", parent = "a")

private fun hello(role: String, offered: Boolean) = """{"t":"hello","protocol":1,"node_id":"m","node_name":"mike","build":"test","role":"$role",""" +
    """"caps":{"manage":true,"herd.order":$offered},"security":{"tier":0,"passkeys":false}}"""

private const val HERD_FRAME =
    """{"t":"herd","panes":[],"nodes":[{"id":"z","name":"zulu","kind":"peer","online":true},""" +
        """{"id":"a","name":"alpha","kind":"peer","online":true},{"id":"m","name":"mike","kind":"local","online":true}]}"""

@OptIn(ExperimentalTestApi::class)
class MachineOrderTest {
    // The table `kampr-client`'s `order` test holds the terminal client to.
    @Test
    fun theMachinesAreInTheOperatorsOrderThenThisMachineThenByName() {
        val tables = listOf(
            listOf(ZULU, node("a", "Alpha"), MIKE) to listOf("m", "a", "z"),
            listOf(node("b", "bravo"), node("c", "Charlie"), node("a", "ALPHA")) to listOf("a", "b", "c"),
            listOf(node("2", "same"), node("3", "Same"), node("1", "SAME")) to listOf("1", "2", "3"),
            listOf(MIKE.copy(order = 2), ALPHA.copy(order = 1), ZULU.copy(order = 0)) to listOf("z", "a", "m"),
            listOf(MIKE, ALPHA, ZULU.copy(order = 5)) to listOf("z", "m", "a"),
        )
        for ((nodes, want) in tables) {
            for (turn in nodes.indices) {
                val herd = Herd(nodes = nodes.drop(turn) + nodes.take(turn), known = true)
                assertEquals(want, herd.orderedNodes().map { it.id })
                assertEquals(want, herd.groups().map { it.node.id })
                val palette = paletteItems(herd, mosaic = false, canCreate = true, canBrowse = true).map { it.title }
                for (verb in listOf("New on ", "Files on ")) {
                    assertEquals(
                        herd.orderedNodes().map { it.name },
                        palette.filter { it.startsWith(verb) }.map { it.removePrefix(verb) },
                    )
                }
            }
        }
    }

    @Test
    fun aPatchMovesTheMachineItOrders() {
        val frame = """{"t":"herd.patch","added":{},"removed_ids":[],"changed":{"nodes":[{"id":"z","name":"zulu","kind":"peer","online":true,"order":0}]}}"""
        val herd = Herd(nodes = listOf(MIKE, ALPHA, ZULU), known = true).applyPatch(Wire.decode(frame) as ServerMsg.HerdPatch)
        assertEquals(listOf("z", "m", "a"), herd.orderedNodes().map { it.id })
    }

    @Test
    fun aMovedMachineStepsOnePlaceAndAContainerStaysUnderItsHost() {
        val herd = Herd(nodes = listOf(MIKE, ALPHA, BOXED, ZULU), known = true)
        val table = listOf(
            Triple("m", 1, listOf("a", "m", "z")),
            Triple("a", -1, listOf("a", "m", "z")),
            Triple("a", 1, listOf("m", "z", "a")),
            Triple("m", -1, null),
            Triple("z", 1, null),
            Triple("a-c-1", -1, null),
            Triple("gone", 1, null),
        )
        for ((id, by, want) in table) assertEquals(want, herd.moved(id, by), "$id $by")
    }

    @Test
    fun theMenuOffersOnlyTheStepsThereAre() {
        val both = listOf("Move up", "Move down")
        val table = listOf(
            Triple("mike", true, listOf("Move down")),
            Triple("alpha", true, both),
            Triple("zulu", true, listOf("Move up")),
            Triple("alpha", false, emptyList()),
        )
        for ((name, offered, want) in table) assertEquals(want, rows("full", offered, name), "$name offered=$offered")
        assertEquals(emptyList(), rows("readonly", true, "alpha"), "a read-only device")
    }

    @Test
    fun pressingItSendsTheWholeOrder() {
        val stub = StubNode(hello("full", true)).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${stub.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                stub.push(HERD_FRAME)
                until("the herd") { app.store.herd.value.nodes.size == 3 }
            }
            runComposeUiTest {
                herd(app)
                open("alpha")
                onNodeWithContentDescription("Move up, alpha").performClick()
                waitForIdle()
                assertEquals(0, count("Move up, alpha"), "the menu stayed over the move it made")
            }
            runBlocking { until("the order") { stub.received.any { "herd.order" in it } } }
            val sent = stub.received.filter { "herd.order" in it }
            assertEquals(listOf(listOf("a", "m", "z")), sent.map { it.substringAfter(""""nodes":[""").substringBefore("]").split(",").map { id -> id.trim('"') } })
            assertTrue(sent.none { "\"node\"" in it }, "the hub's own op named a node to be routed by: $sent")
        } finally {
            app.connection.disconnect()
            scope.cancel()
            stub.stop()
        }
    }

    private fun rows(role: String, offered: Boolean, name: String): List<String> {
        val scope = CoroutineScope(SupervisorJob())
        val store = KamprStore()
        val app = AppState(scope, store, MemoryPrefs(), null)
        for (frame in listOf(hello(role, offered), HERD_FRAME)) store.accept(Wire.decode(frame)!!)
        val found = mutableListOf<String>()
        try {
            runComposeUiTest {
                herd(app)
                open(name)
                found += listOf("Move up", "Move down").filter { count("$it, $name") > 0 }
            }
        } finally {
            scope.cancel()
        }
        return found
    }

    private fun ComposeUiTest.herd(app: AppState) = setContent {
        val herd by app.store.herd.collectAsState()
        CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalManage provides AppManage(app)) {
            Box(Modifier.size(420.dp, 900.dp)) { HerdPortrait(herd, ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), {}, null) }
        }
    }

    private fun ComposeUiTest.open(name: String) {
        onNodeWithContentDescription("More for $name").performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.count(label: String) = onAllNodesWithContentDescription(label).fetchSemanticsNodes().size
}
