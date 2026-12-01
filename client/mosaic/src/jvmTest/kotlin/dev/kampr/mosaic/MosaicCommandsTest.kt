package dev.kampr.mosaic

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CommandDeck
import dev.kampr.shared.ui.FallbackSurfaces
import dev.kampr.shared.ui.LocalCommandDeck
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private object Cells : PaneSurfaces by FallbackSurfaces {
    var covered = false

    @Composable
    override fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier) {
        covered = LocalCovered.current
        Box(modifier)
    }

    @Composable override fun Conversation(pane: PaneState, info: PaneInfo?, modifier: Modifier) = Box(modifier)

    @Composable override fun KeyRow(pane: PaneState, compact: Boolean, modifier: Modifier) = Box(modifier)
}

private const val TALL = "01JNODE/n:tall"
private const val TOP = "01JNODE/n:top"
private const val FOOT = "01JNODE/n:foot"

private val TAB = """{"t":"herd","nodes":[{"id":"01JNODE","name":"comingclean","kind":"local"}],"panes":[
    {"id":"$TALL","node_id":"01JNODE","provider":"native","tile":{"group":"g","path":[{"split":"right","ratio":400}]}},
    {"id":"$TOP","node_id":"01JNODE","provider":"native","tile":{"group":"g","path":[{"split":"right","ratio":400,"second":true},{"split":"down","ratio":500}]}},
    {"id":"$FOOT","node_id":"01JNODE","provider":"native","tile":{"group":"g","path":[{"split":"right","ratio":400,"second":true},{"split":"down","ratio":500,"second":true}]}}
]}"""

private fun tokens() = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
    .let { KamprTokens(SoftTheme, it, typography(it, SoftTheme.label, TypeScale.Desk)) }

@OptIn(ExperimentalTestApi::class)
class MosaicCommandsTest {
    private fun inMosaic(block: ComposeUiTest.(AppState, CommandDeck, MosaicState) -> Unit) = runComposeUiTest {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val store = KamprStore()
        val state = AppState(scope, store, MemoryPrefs(), null)
        val deck = CommandDeck(state, mosaic = true)
        val host = MosaicSurfaces()
        try {
            store.accept(Wire.decode(TAB) ?: error("undecodable"))
            state.openPane(TOP)
            state.openTab(TOP)
            setContent {
                CompositionLocalProvider(LocalTokens provides tokens(), LocalPaneIo provides ArtboardIo, LocalCommandDeck provides deck) {
                    Box(Modifier.size(1000.dp, 800.dp)) { if (state.screen == Screen.Mosaic) host.Mosaic(state, Breakpoint.Desktop, Cells, Modifier) }
                }
            }
            waitForIdle()
            block(state, deck, host.held!!)
        } finally {
            scope.cancel()
        }
    }

    private fun ComposeUiTest.run(deck: CommandDeck, id: String) {
        runOnIdle { assertTrue(deck.run(id), id) }
        waitForIdle()
    }

    @Test
    fun theFocusMovesToTheCellOnThatSide() = inMosaic { state, deck, mosaic ->
        runOnIdle { mosaic.focus(TALL) }
        waitForIdle()
        run(deck, "mosaic.right")
        assertTrue(mosaic.focused in listOf(TOP, FOOT))
        runOnIdle { mosaic.focus(TOP) }
        waitForIdle()
        for ((way, to) in listOf("down" to FOOT, "down" to FOOT, "left" to TALL, "left" to TALL, "up" to TALL)) {
            run(deck, "mosaic.$way")
            assertEquals(to, mosaic.focused, way)
        }
        assertEquals(TALL, state.paneInHand)
    }

    // What is typed with the picker up is the picker's.
    @Test
    fun theCellsStandDownUnderThePanePicker() = inMosaic { _, deck, _ ->
        assertEquals(false, Cells.covered)
        run(deck, "mosaic.add")
        assertEquals(true, Cells.covered, "the cells under the picker still take the keyboard")
    }

    @Test
    fun theFocusedCellIsZoomedPutBackAndTakenOut() = inMosaic { state, deck, mosaic ->
        runOnIdle { mosaic.focus(FOOT) }
        waitForIdle()
        run(deck, "mosaic.zoom")
        assertEquals(FOOT, (state.screen as Screen.Pane).paneId)
        run(deck, "mosaic.zoom")
        assertEquals(Screen.Mosaic, state.screen)
        assertEquals(listOf(TALL, TOP, FOOT), mosaic.panes, "zooming a cell is not rearranging")
        run(deck, "pane.next")
        assertEquals(TALL, mosaic.focused, "the panes of a mosaic are its cells")
        run(deck, "mosaic.remove")
        assertEquals(listOf(TOP, FOOT), mosaic.panes)
    }
}
