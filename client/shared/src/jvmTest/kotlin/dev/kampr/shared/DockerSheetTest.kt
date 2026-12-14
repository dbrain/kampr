package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ContainerWatch
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.DockerSheet
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.ui.Sheet
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ContainerInfo
import dev.kampr.shared.wire.DockerAction
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import dev.kampr.shared.wire.dockerDetailOf
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.serialization.json.JsonObject
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val NODE_ID = "01JHOST"
private const val CID = "f49c60fac115"
private const val NOW_SEC = 1_794_220_000L

private val PHONE_WIDTH = 380.dp

private const val MANAGING =
    """{"t":"hello","protocol":1,"node_id":"01JHOST","node_name":"front","build":"test",""" +
        """"role":"full","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private const val HERD =
    """{"t":"herd","nodes":[{"id":"01JHOST","name":"front","kind":"local","online":true,"docker":true,""" +
        """"containers":[{"id":"$CID","name":"kobbler-postgres-test-1","image":"postgres:18.6","state":"running"}]}],"panes":[]}"""

private val DETAIL = """
{"id":"$CID","name":"kobbler-postgres-test-1","image":"postgres:18.6","state":"running","health":"unhealthy",
 "started_at":${NOW_SEC - 600},"restarts":2,
 "env":["POSTGRES_DB=kobbler"],"mounts":[{"src":"/srv/pg","dst":"/var/lib/postgresql","mode":"rw"}],
 "ports":["5432→5432/tcp"],
 "health_log":[{"exit_code":1,"output":"pg_isready: no response"}],
 "logs":[{"stream":"stderr","line":"FATAL: the database system is starting up"}],
 "stats":{"cpu_pct":12.5,"mem_used":44040192,"mem_limit":1073741824},
 "events":[{"at":${NOW_SEC - 300},"action":"oom"},{"at":${NOW_SEC - 300},"action":"die","exit_code":137}]}
"""

private const val REFUSED = """{"t":"managed","op":"docker.restart","ok":false,"code":"docker","message":"no such container"}"""

private const val SHELL_MADE = """{"t":"managed","op":"docker.shell","ok":true,"id":"01JHOST/n:sh1"}"""

private const val SHELL_PANE = """{"id":"01JHOST/n:sh1","node_id":"01JHOST","provider":"native","container":"kobbler-postgres-test-1","updated_at":"7"}"""

private fun detailAck(detail: String = DETAIL) = """{"t":"managed","op":"docker.detail","ok":true,"detail":$detail}"""

private fun op(action: DockerAction) = ManageOp.Docker(action, NODE_ID, CID)

private val NODE = NodeInfo(id = NODE_ID, name = "front", kind = "local")

private val RUNNING = ContainerInfo(id = CID, name = "kobbler-postgres-test-1", image = "postgres:18.6", state = "running")

@OptIn(ExperimentalTestApi::class, ExperimentalCoroutinesApi::class)
class DockerSheetTest {
    @Test
    fun anOpenSheetAsksForTheDetailAtOnceAndEveryThreeSecondsUntilItCloses() {
        val scope = TestScope()
        val sent = mutableListOf<ManageOp>()
        val watch = ContainerWatch(scope.backgroundScope, send = { sent += it })
        watch.watch(NODE_ID, CID)
        scope.runCurrent()
        assertEquals(listOf<ManageOp>(op(DockerAction.Detail)), sent)
        scope.advanceTimeBy(3_001)
        assertEquals(2, sent.size)
        scope.advanceTimeBy(3_000)
        assertEquals(3, sent.size)
        watch.stop()
        scope.advanceTimeBy(10_000)
        assertEquals(3, sent.size, "a closed sheet kept polling")
    }

    @Test
    fun eachAskCarriesTheLastCursorAndADeltaIsLaidOverWhatIsHeld() {
        val scope = TestScope()
        val sent = mutableListOf<ManageOp>()
        val watch = ContainerWatch(scope.backgroundScope, send = { sent += it })
        watch.watch(NODE_ID, CID)
        scope.runCurrent()
        assertEquals(null, (sent.last() as ManageOp.Docker).since)
        watch.acked(Wire.decode(detailAck(DETAIL.trim().dropLast(1) + ""","cursor":"c1"}""")) as ServerMsg.Managed)
        scope.advanceTimeBy(3_001)
        assertEquals("c1", (sent.last() as ManageOp.Docker).since)
        val delta = """{"id":"$CID","name":"kobbler-postgres-test-1","state":"running","delta":true,"since":"c1","cursor":"c2",""" +
            """"kept":["env","mounts","health_log"],"logs":[{"stream":"stdout","line":"ready"}],"stats":{"cpu_pct":3.0}}"""
        watch.acked(Wire.decode(detailAck(delta)) as ServerMsg.Managed)
        val held = watch.detail!!
        assertEquals(listOf("FATAL: the database system is starting up", "ready"), held.more.logs.map { it.line })
        assertEquals(listOf("POSTGRES_DB=kobbler"), held.more.env)
        assertEquals(3.0, held.more.stats?.cpuPct)
        assertEquals(2, held.more.events.size, "a delta's events are only the new ones, and there were none")
        watch.acked(Wire.decode(detailAck(delta.replace("\"c2\"", "\"c3\""))) as ServerMsg.Managed)
        assertEquals(2, watch.detail!!.more.logs.size, "a delta from a cursor no longer held was laid over it")
        scope.advanceTimeBy(3_000)
        assertEquals("c2", (sent.last() as ManageOp.Docker).since)
        watch.stop()
    }

    private fun pushed(rid: Int, detail: String) = ServerMsg.DockerDetail(rid, Wire.json.parseToJsonElement(detail) as JsonObject)

    @Test
    fun aNodeThatPushesIsWatchedOnceAndNeverAskedAgain() {
        val scope = TestScope()
        val sent = mutableListOf<ManageOp>()
        val posted = mutableListOf<ClientMsg>()
        val watch = ContainerWatch(scope.backgroundScope, send = { sent += it }, post = { posted += it }, pushes = { true })
        watch.watch(NODE_ID, CID)
        scope.runCurrent()
        val rid = (posted.single() as ClientMsg.DockerWatch).rid
        assertEquals(ClientMsg.DockerWatch(rid, NODE_ID, CID), posted.single())
        watch.pushed(pushed(rid, DETAIL.trim().dropLast(1) + ""","cursor":"c1"}"""))
        watch.pushed(
            pushed(
                rid,
                """{"id":"$CID","name":"kobbler-postgres-test-1","state":"running","delta":true,"since":"c1","cursor":"c2",""" +
                    """"kept":["env","mounts","health_log"],"logs":[{"stream":"stdout","line":"ready"}]}""",
            ),
        )
        assertEquals(listOf("FATAL: the database system is starting up", "ready"), watch.detail?.more?.logs?.map { it.line })
        watch.pushed(pushed(rid + 1, DETAIL))
        assertEquals(2, watch.detail?.more?.logs?.size, "another watch's frame was taken for this one")
        scope.advanceTimeBy(30_000)
        assertTrue(sent.isEmpty(), "a pushed sheet asked anyway: $sent")
        watch.stop()
        assertEquals(ClientMsg.DockerUnwatch(rid), posted.last())
    }

    @Test
    fun aDeltaThatDoesNotFollowWatchesAgainFromAWholeOne() {
        val scope = TestScope()
        val posted = mutableListOf<ClientMsg>()
        val watch = ContainerWatch(scope.backgroundScope, send = {}, post = { posted += it }, pushes = { true })
        watch.watch(NODE_ID, CID)
        val first = (posted.single() as ClientMsg.DockerWatch).rid
        watch.pushed(pushed(first, DETAIL.trim().dropLast(1) + ""","cursor":"c1"}"""))
        watch.pushed(pushed(first, """{"id":"$CID","delta":true,"since":"c0","cursor":"c9"}"""))
        assertEquals(ClientMsg.DockerUnwatch(first), posted[1])
        val again = (posted[2] as ClientMsg.DockerWatch).rid
        assertTrue(again != first)
        watch.reconnected()
        assertTrue((posted.last() as ClientMsg.DockerWatch).rid != again, "a new socket holds no watch, so it is asked again")
    }

    @Test
    fun aHubThatCannotRelayAWatchIsAskedEveryThreeSecondsInstead() {
        val scope = TestScope()
        val sent = mutableListOf<ManageOp>()
        val posted = mutableListOf<ClientMsg>()
        val watch = ContainerWatch(scope.backgroundScope, send = { sent += it }, post = { posted += it }, pushes = { true })
        watch.watch(NODE_ID, CID)
        val rid = (posted.single() as ClientMsg.DockerWatch).rid
        watch.ended(ServerMsg.DockerError(rid, "unsupported", "that node answers docker.detail only when asked"))
        scope.runCurrent()
        assertEquals(listOf<ManageOp>(op(DockerAction.Detail)), sent)
        scope.advanceTimeBy(3_001)
        assertEquals(2, sent.size)
        assertNull(watch.refusal, "an older node is not a failure to show")
    }

    @Test
    fun aFramePushedOnTheSocketReachesTheOpenSheet() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val store = KamprStore()
            val state = AppState(scope, store, MemoryPrefs(), null).apply { go(Screen.Herd) }
            store.accept(Wire.decode(MANAGING.replace("\"manage\":true", "\"manage\":true,\"docker.watch\":true"))!!)
            store.accept(Wire.decode(HERD)!!)
            AppManage(state).openContainer(NODE_ID, CID)
            store.accept(Wire.decode("""{"t":"docker.detail","rid":1,"detail":$DETAIL}""")!!)
            assertEquals("pg_isready: no response", state.containers.detail?.more?.healthLog?.single()?.output)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun aDetailForAnotherContainerIsNotThisOnes() {
        val scope = TestScope()
        val watch = ContainerWatch(scope.backgroundScope, send = {})
        watch.watch(NODE_ID, CID)
        watch.acked(Wire.decode(detailAck("""{"id":"other","name":"x","state":"running"}""")) as ServerMsg.Managed)
        assertNull(watch.detail)
        watch.acked(Wire.decode(detailAck()) as ServerMsg.Managed)
        assertEquals(12.5, watch.detail?.more?.stats?.cpuPct)
        watch.stop()
        assertNull(watch.detail)
    }

    @Test
    fun theAppOpensTheSheetHoldsTheDetailAndStopsWatchingOnClose() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val store = KamprStore()
            val state = AppState(scope, store, MemoryPrefs(), null).apply { go(Screen.Herd) }
            store.accept(Wire.decode(MANAGING)!!)
            store.accept(Wire.decode(HERD)!!)
            AppManage(state).openContainer(NODE_ID, CID)
            assertEquals(Sheet.Container(NODE_ID, CID), state.sheet)
            assertEquals(NODE_ID to CID, state.containers.watching)
            store.accept(Wire.decode(detailAck())!!)
            assertEquals("pg_isready: no response", state.containers.detail?.more?.healthLog?.single()?.output)
            state.closeSheet()
            assertNull(state.containers.watching)
            AppManage(state).openContainer(NODE_ID, CID)
            state.go(Screen.Fleet)
            assertNull(state.containers.watching, "leaving the screen closes the sheet and its poll")
        } finally {
            scope.cancel()
        }
    }

    private fun sheet(
        container: ContainerInfo,
        sent: MutableList<ManageOp>,
        refusal: () -> String? = { null },
        detail: () -> String? = { DETAIL },
        breakpoint: Breakpoint = Breakpoint.Portrait,
    ): @androidx.compose.runtime.Composable () -> Unit = {
        CompositionLocalProvider(LocalTokens provides phoneTokens()) {
            Box(Modifier.size(PHONE_WIDTH, 800.dp)) {
                DockerSheet(
                    breakpoint = breakpoint,
                    node = NODE,
                    container = container,
                    detail = detail()?.let { dockerDetailOf(Wire.json.parseToJsonElement(it) as JsonObject) },
                    refusal = refusal(),
                    now = NOW_SEC * 1000.0,
                    onManage = { sent += it },
                    onDismiss = {},
                )
            }
        }
    }

    @Test
    fun eachTabSaysItsPartOfWhyAndWhatItIsUsing() = runComposeUiTest {
        setContent(sheet(RUNNING, mutableListOf()))
        fun shows(text: String) = assertTrue(onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty(), "missing: $text")
        for ((tab, texts) in listOf(
            "Info tab" to listOf("pg_isready: no response", "5432→5432/tcp", "die 137"),
            "Logs tab" to listOf("FATAL: the database system is starting up"),
            "Env tab" to listOf("POSTGRES_DB=kobbler"),
            "Mounts tab" to listOf("/srv/pg → /var/lib/postgresql"),
            "Stats tab" to listOf("12.5%", "42 MB of 1.0 GB"),
        )) {
            onNodeWithContentDescription(tab).performClick()
            waitForIdle()
            texts.forEach(::shows)
        }
        assertEquals(0, onAllNodesWithText("POSTGRES_DB=kobbler", substring = true).fetchSemanticsNodes().size, "one tab at a time")
    }

    @Test
    fun theStateIsAChipBesideTheNameAndTheWaitIsASpinner() = runComposeUiTest {
        setContent(sheet(RUNNING.copy(health = "unhealthy", restarts = 3), mutableListOf(), detail = { null }))
        for (chip in listOf("running", "unhealthy", "↻3")) {
            assertEquals(1, onAllNodesWithText(chip).fetchSemanticsNodes().size, chip)
        }
        assertEquals(1, onAllNodesWithContentDescription("Asking the node").fetchSemanticsNodes().size)
        assertEquals(0, onAllNodesWithText("Asking the node…").fetchSemanticsNodes().size)
    }

    @Test
    fun aFailingAdoptionSaysWhyAtTheTop() = runComposeUiTest {
        val why = "kobbler-postgres-test-1 has a read-only root filesystem, so kampr can't be copied into it"
        setContent(sheet(RUNNING.copy(child = "01JHOST-c-$CID", adoptError = why), mutableListOf()))
        assertEquals(1, onAllNodesWithText(why).fetchSemanticsNodes().size)
    }

    @Test
    fun eachActionOfARunningContainerSendsItsOpWithNoConfirmation() = runComposeUiTest {
        val sent = mutableListOf<ManageOp>()
        setContent(sheet(RUNNING, sent))
        for ((label, action) in listOf(
            "Restart" to DockerAction.Restart,
            "Stop" to DockerAction.Stop,
            "Kill" to DockerAction.Kill,
            "Adopt: run kampr inside it" to DockerAction.Adopt,
            "Open shell" to DockerAction.Shell,
        )) {
            onNodeWithContentDescription(label).performClick()
            assertEquals(op(action), sent.last(), label)
        }
        for (absent in listOf("Start", "Release: stop running kampr inside it", "Remove this container")) {
            assertEquals(0, onAllNodesWithContentDescription(absent).fetchSemanticsNodes().size, absent)
        }
    }

    @Test
    fun aStoppedAdoptedContainerOffersStartReleaseAndRemove() = runComposeUiTest {
        val sent = mutableListOf<ManageOp>()
        setContent(sheet(RUNNING.copy(state = "exited", exitCode = 1, child = "01JHOST-c-$CID"), sent))
        onNodeWithContentDescription("Start").performClick()
        onNodeWithContentDescription("Release: stop running kampr inside it").performClick()
        onNodeWithContentDescription("Remove this container").performClick()
        assertEquals(listOf<ManageOp>(op(DockerAction.Start), op(DockerAction.Release)), sent, "removed without asking")
        onNodeWithText("Remove container").performClick()
        assertEquals(listOf<ManageOp>(op(DockerAction.Start), op(DockerAction.Release), op(DockerAction.Remove)), sent)
        for (absent in listOf("Stop", "Open shell", "Kill")) {
            assertEquals(0, onAllNodesWithContentDescription(absent).fetchSemanticsNodes().size, absent)
        }
    }

    private fun withLogs(lines: List<String>, mounts: String = "[]") = DETAIL.trim().dropLast(1) + ""","mounts":$mounts,"logs":[""" + lines.joinToString(",") { """{"stream":"stdout","line":"$it"}""" } + "]}"

    private fun androidx.compose.ui.test.ComposeUiTest.right(text: String) = onAllNodesWithText(text, substring = true).fetchSemanticsNodes().single().let { it.positionInRoot.x + it.size.width }

    private fun androidx.compose.ui.test.ComposeUiTest.rootRight() = with(density) { PHONE_WIDTH.toPx() }

    @Test
    fun aLongMountWrapsRatherThanHidingWhereItGoes() = runComposeUiTest {
        val long = """[{"src":"/home/dbrain/dev/kobbler/deploy/postgres/init","dst":"/docker-entrypoint-initdb.d","mode":"ro"}]"""
        setContent(sheet(RUNNING, mutableListOf(), detail = { withLogs(emptyList(), long) }))
        onNodeWithContentDescription("Mounts tab").performClick()
        waitForIdle()
        assertTrue(right("initdb.d (ro)") <= rootRight(), "the mount's end is off the side of the sheet")
    }

    @Test
    fun aPhoneWrapsLongLogLinesAndTheOperatorCanTurnThatOff() = runComposeUiTest {
        val line = "LOG:  database system was interrupted; last known up at 2026-12-13 22:36:01 UTC and more after that"
        setContent(sheet(RUNNING, mutableListOf(), detail = { withLogs(listOf(line)) }))
        onNodeWithContentDescription("Logs tab").performClick()
        waitForIdle()
        assertTrue(right("last known up") <= rootRight(), "a phone's log line runs off the side")
        onNodeWithContentDescription("Wrap lines").performClick()
        waitForIdle()
        assertTrue(right("last known up") > rootRight(), "unwrapped, a line keeps its length")
    }

    @Test
    fun logsReadFurtherUpAreNotPulledBackToTheTail() = runComposeUiTest {
        var count by mutableStateOf(80)
        setContent(sheet(RUNNING, mutableListOf(), detail = { withLogs((0 until count).map { "line-$it" }) }))
        onNodeWithContentDescription("Logs tab").performClick()
        waitForIdle()
        // Bounds in root are clipped to the scrolled box, so a line out of its view has none.
        fun shown(text: String) = onAllNodesWithText(text).fetchSemanticsNodes().any { it.boundsInRoot.height > 0f }
        count = 81
        waitForIdle()
        assertTrue(shown("line-80"), "at the tail, a new line is followed")
        onNodeWithText("line-70").performTouchInput { swipe(center, center + Offset(0f, 300f), durationMillis = 300) }
        waitForIdle()
        count = 82
        waitForIdle()
        assertTrue(!shown("line-81"), "a new line pulled the reader back down")
    }

    @Test
    fun aRefusalIsSaidInTheSheet() = runComposeUiTest {
        var refusal by mutableStateOf<String?>(null)
        setContent(sheet(RUNNING, mutableListOf(), refusal = { refusal }))
        refusal = "no such container"
        waitForIdle()
        assertNotNull(onAllNodesWithText("no such container").fetchSemanticsNodes().firstOrNull())
    }

    // The shell opens the way every other made pane does, when the patch carrying it lands.
    @Test
    fun aShellOpensThePaneTheAckNamesAndARefusalReachesTheSheet() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val store = KamprStore()
            val state = AppState(scope, store, MemoryPrefs(), null).apply { go(Screen.Herd) }
            store.accept(Wire.decode(MANAGING)!!)
            store.accept(Wire.decode(HERD)!!)
            state.openContainer(NODE_ID, CID)
            store.accept(Wire.decode(REFUSED)!!)
            assertEquals("no such container", state.containers.refusal)
            state.containers.act(op(DockerAction.Restart))
            assertNull(state.containers.refusal, "a new press clears the old refusal")
            store.accept(Wire.decode(SHELL_MADE)!!)
            store.accept(Wire.decode(detailAck())!!)
            assertNull(state.sheet, "the sheet gives way to the shell")
            store.accept(Wire.decode(HERD.replace("\"panes\":[]", "\"panes\":[$SHELL_PANE]"))!!)
            assertEquals("$NODE_ID/n:sh1", (state.screen as Screen.Pane).paneId)
        } finally {
            scope.cancel()
        }
    }
}
