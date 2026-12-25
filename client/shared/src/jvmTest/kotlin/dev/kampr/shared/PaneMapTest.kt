package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import androidx.navigationevent.compose.LocalNavigationEventDispatcherOwner
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.model.lastLine
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppScaffold
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AuthSurface
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.MAP_TAG
import dev.kampr.shared.ui.NoMosaic
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.ui.mapFrame
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val NODE = "01JNODE"
private const val MAP = "Show a map of this tab's 3 panes"
private const val A = "$NODE/w1:p1"
private const val B = "$NODE/w1:p2"
private const val D = "$NODE/w1:p3"
private const val ALONE = "$NODE/w2:p1"

private fun greeting(role: String) = """{"t":"hello","protocol":1,"node_id":"$NODE","node_name":"desk","build":"test","role":"$role","caps":{"manage":${role == "full"}},"security":{"tier":0,"passkeys":false}}"""

private fun herd(vararg panes: String) = """{"t":"herd","nodes":[{"id":"$NODE","name":"desk","kind":"local"}],"panes":[${panes.joinToString(",")}]}"""

private val PANE_A = """{"id":"$A","node_id":"$NODE","workspace":"left","cols":80,"rows":50,"tile":{"group":"$NODE/t","path":[{"split":"right","ratio":400}]}}"""
private val PANE_B = """{"id":"$B","node_id":"$NODE","workspace":"upper","cols":120,"rows":25,"agent":"claude","agent_status":"working","tile":{"group":"$NODE/t","path":[{"split":"right","ratio":400,"second":true},{"split":"down","ratio":500}]}}"""
private val PANE_D = """{"id":"$D","node_id":"$NODE","workspace":"lower","provider":"muffit","has_conversation":true,"cols":120,"rows":25,"tile":{"group":"$NODE/t","path":[{"split":"right","ratio":400,"second":true},{"split":"down","ratio":500,"second":true}]}}"""
private val PANE_ALONE = """{"id":"$ALONE","node_id":"$NODE","workspace":"alone"}"""

private val AUTH = AuthSurface(
    setup = null,
    devices = emptyList(),
    currentDeviceId = null,
    pairingCode = null,
    failure = null,
    onPairingCode = {},
    onRevoke = {},
    onRenew = {},
    onDismissFailure = {},
)

private object Drawn : PaneSurfaces by BlankSurfaces {
    var drawn = 0

    @Composable override fun Miniature(pane: PaneState, modifier: Modifier) {
        DisposableEffect(Unit) {
            drawn++
            onDispose { drawn-- }
        }
        Box(modifier) { BasicText("grid of ${pane.id}") }
    }
}

@OptIn(ExperimentalTestApi::class)
class PaneMapTest {
    private fun app(
        breakpoint: Breakpoint = Breakpoint.Portrait,
        still: Boolean = true,
        role: String = "full",
        block: ComposeUiTest.(AppState, SystemBackWindow) -> Unit,
    ) {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val store = KamprStore()
        store.accept(Wire.decode(greeting(role)) ?: error("hello"))
        store.accept(Wire.decode(herd(PANE_D, PANE_A, PANE_B, PANE_ALONE)) ?: error("herd"))
        val prefs = MemoryPrefs()
        prefs.set("endpoint", "http://127.0.0.1:8790")
        prefs.set("token", "tok")
        val state = AppState(scope, store, prefs, null)
        val (w, h) = if (breakpoint == Breakpoint.Landscape) 840.dp to 400.dp else 400.dp to 840.dp
        try {
            runComposeUiTest {
                val window = SystemBackWindow()
                setContent {
                    CompositionLocalProvider(
                        LocalTokens provides phoneTokens(),
                        LocalSafeArea provides BARS,
                        LocalReduceMotion provides still,
                        LocalNavigationEventDispatcherOwner provides window,
                    ) {
                        Box(Modifier.size(w, h).testTag("root")) {
                            AppScaffold(state, breakpoint, Drawn, NoMosaic, { 0.0 }, AUTH, ConnectionStatus.Live(role), null)
                        }
                    }
                }
                state.openPane(A, PaneView.Terminal)
                waitForIdle()
                block(state, window)
            }
        } finally {
            scope.cancel()
        }
    }

    private fun ComposeUiTest.openTheMap() {
        if (onAllNodesWithContentDescription(MAP).fetchSemanticsNodes().isEmpty()) {
            onNodeWithContentDescription("More about this pane", substring = true).performClick()
            waitForIdle()
        }
        onNodeWithContentDescription(MAP).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.cell(title: String) = onNode(hasContentDescription("Go to $title", substring = true))

    @Test
    fun theMapIsTheTabsOwnSplitAndSaysWhereYouAre() {
        for (breakpoint in listOf(Breakpoint.Portrait, Breakpoint.Landscape)) {
            for (role in listOf("full", "readonly")) {
                app(breakpoint, role = role) { _, _ ->
                    openTheMap()
                    val a = cell("left").getBoundsInRoot()
                    val b = cell("upper").getBoundsInRoot()
                    val d = cell("lower").getBoundsInRoot()
                    val whole = (b.right - a.left).value
                    assertEquals(0.4f, (a.right - a.left).value / whole, 0.02f, "$breakpoint")
                    assertEquals(a.top.value, b.top.value, 1f)
                    assertEquals(b.left.value, d.left.value, 1f)
                    assertTrue(d.top > b.bottom)
                    assertEquals(a.bottom.value, d.bottom.value, 1f)
                    assertEquals(true, cell("left").fetchSemanticsNode().config[SemanticsProperties.Selected])
                    assertEquals(false, cell("upper").fetchSemanticsNode().config[SemanticsProperties.Selected])
                    assertEquals("Working, pane 2 of 3", cell("upper").fetchSemanticsNode().config[SemanticsProperties.StateDescription])
                }
            }
        }
    }

    @Test
    fun itWatchesThePanesOnlyWhileItIsOpen() = app { state, window ->
        assertEquals(setOf(A), state.connection.observedPanes())
        openTheMap()
        assertEquals(setOf(A, B, D), state.connection.observedPanes())
        window.press()
        waitForIdle()
        assertEquals(Screen.Pane(A, PaneView.Terminal), state.screen, "back closes the map and not the pane")
        assertEquals(setOf(A), state.connection.observedPanes())

        openTheMap()
        onNodeWithContentDescription("Close the map").performClick()
        waitForIdle()
        assertEquals(setOf(A), state.connection.observedPanes())
        onNodeWithTag(MAP_TAG).assertDoesNotExist()

        openTheMap()
        state.back()
        waitForIdle()
        assertEquals(emptySet(), state.connection.observedPanes())
    }

    @Test
    fun aTapGoesToThePaneAndLetsTheRestGo() {
        for (still in listOf(true, false)) {
            app(still = still) { state, _ ->
                openTheMap()
                cell("upper").performClick()
                waitForIdle()
                assertEquals(B, (state.screen as Screen.Pane).paneId)
                assertEquals(setOf(B), state.connection.observedPanes())
                onNodeWithTag(MAP_TAG).assertDoesNotExist()
            }
        }
    }

    @Test
    fun theZoomRunsOverThePaneAlreadyOpenUnderIt() = app(still = false) { state, _ ->
        openTheMap()
        mainClock.autoAdvance = false
        cell("upper").performClick()
        mainClock.advanceTimeBy(64)
        assertEquals(B, (state.screen as Screen.Pane).paneId, "open at once")
        onNodeWithTag(MAP_TAG).assertDoesNotExist()
        onNodeWithContentDescription("More about this pane", substring = true).assertExists()
        assertEquals(2, Drawn.drawn, "the miniatures are still on their way off")
        mainClock.advanceTimeBy(600)
        assertEquals(0, Drawn.drawn, "and then they are gone")
        mainClock.autoAdvance = true
        waitForIdle()
    }

    @Test
    fun aTabThatLosesItsPanesTakesItsCellsAndItsWatchesWithIt() = app { state, _ ->
        openTheMap()
        state.store.accept(Wire.decode(herd(PANE_A, PANE_B, PANE_ALONE)) ?: error("herd"))
        waitForIdle()
        assertEquals(setOf(A, B), state.connection.observedPanes())
        state.store.accept(Wire.decode(herd(PANE_A, PANE_ALONE)) ?: error("herd"))
        waitForIdle()
        onNodeWithTag(MAP_TAG).assertDoesNotExist()
        assertEquals(setOf(A), state.connection.observedPanes())
    }

    @Test
    fun aPaneInNoTabHasNoMap() = app { state, _ ->
        state.openPane(ALONE, PaneView.Terminal)
        waitForIdle()
        onNode(hasContentDescription("Show a map", substring = true)).assertDoesNotExist()
        state.openMap()
        waitForIdle()
        assertEquals(setOf(ALONE), state.connection.observedPanes())
    }

    @Test
    fun aSwipeAlongTheTitleFlipsToTheNeighbourAndStopsAtTheEnds() = app { state, _ ->
        fun swipe(dx: Float) {
            onNodeWithTag("root").performTouchInput {
                down(Offset(200.dp.toPx(), 70.dp.toPx()))
                repeat(8) { moveBy(Offset(dx.dp.toPx(), 0f)) }
                up()
            }
            waitForIdle()
        }
        for ((dx, want) in listOf(-12f to B, -12f to D, -12f to D, 12f to B, 2f to B, 12f to A)) {
            swipe(dx)
            assertEquals(want, (state.screen as Screen.Pane).paneId, "$dx")
        }
    }

    @Test
    fun theFrameIsTheTabsShapeInsideTheField() {
        val tree = TileNode.Split(false, 500, TileNode.Leaf("a"), TileNode.Leaf("b"))
        val wide = mapFrame(tree, Rect(0f, 0f, 1000f, 300f)) { 100 to 50 }
        assertEquals(2f, wide.width / wide.height, 0.01f)
        assertEquals(300f, wide.height)
        assertEquals(200f, wide.left)
        val tall = mapFrame(tree, Rect(0f, 0f, 400f, 900f)) { 100 to 50 }
        assertEquals(400f, tall.width)
        assertTrue(tall.height > 300f && tall.bottom <= 900f, "$tall")
        assertEquals(0f, mapFrame(tree, Rect(0f, 0f, 0f, 0f)) { 0 to 0 }.width)
    }

    @Test
    fun theLastLineIsTheNewestThingSaid() {
        val pane = KamprStore().pane("x")
        assertNull(pane.lastLine())
        pane.applyConvo(ServerMsg.Convo("x", null, false, listOf(Turn("1", blocks = listOf(Block.Md("first\n\nlast words\n\n"))), Turn("2", blocks = emptyList()))))
        assertEquals("last words", pane.lastLine())
    }
}
