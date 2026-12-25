package dev.kampr.mosaic

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.v2.runSkikoComposeUiTest
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FallbackSurfaces
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PANE_LINE
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.named
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals

private class Drawn : PaneSurfaces by FallbackSurfaces {
    val cells = HashMap<String, Rect>()

    @Composable
    override fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier) = Box(modifier.onGloballyPositioned { cells[pane.id] = it.boundsInRoot() }.named("Terminal of ${pane.id}"))

    @Composable
    override fun Conversation(pane: PaneState, info: PaneInfo?, modifier: Modifier) = Box(modifier.named("Conversation of ${pane.id}"))

    @Composable
    override fun KeyRow(pane: PaneState, compact: Boolean, modifier: Modifier) = Box(modifier)
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.wall(fixture: Fixture, surfaces: PaneSurfaces, onAdd: () -> Unit = {}) {
    setContent {
        CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk, Ground.Dark), LocalPaneIo provides ArtboardIo) {
            Box(Modifier.fillMaxSize()) { MosaicScreen(fixture.store, fixture.mosaic, fixture.store.herd.value, surfaces, onAdd) }
        }
    }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.count(label: String) = onAllNodesWithContentDescription(label, substring = true).fetchSemanticsNodes().size

// The operator: "with the split pane parts we should aim for space, ideally we avoid double headers."
@OptIn(ExperimentalTestApi::class)
class MosaicLineTest {
    private fun talking() = Fixture().apply {
        fourPanes()
        val herd = herdMessage()
        store.accept(ServerMsg.Herd(herd.nodes, herd.panes.map { it.copy(hasConversation = true, converses = true) }))
    }

    @Test
    fun theWallIsAllCellsWithASeamBetweenThem() = runSkikoComposeUiTest(Size(1440f, 900f), Density(1f)) {
        val drawn = Drawn()
        wall(Fixture().apply { fourPanes() }, drawn)
        val cells = drawn.cells.values
        assertEquals(4, cells.size)
        assertEquals(Rect(0f, 0f, 1440f, 900f), cells.reduce { a, b -> Rect(minOf(a.left, b.left), minOf(a.top, b.top), maxOf(a.right, b.right), maxOf(a.bottom, b.bottom)) })
        assertEquals(1439f * 899f, cells.sumOf { (it.width * it.height).toDouble() }.toFloat(), "more than a seam is between the cells")
    }

    @Test
    fun theFocusedCellHasTheControlsAndNoOtherCellHasAny() = runSkikoComposeUiTest(Size(1440f, 900f), Density(1f)) {
        val fixture = talking()
        wall(fixture, Drawn())
        for (control in listOf(WALL, "Remove ", "Terminal view", "Conversation view")) assertEquals(1, count(control), control)
        val at = onNodeWithContentDescription(WALL).fetchSemanticsNode().boundsInRoot
        assertEquals(PANE_LINE.value, at.bottom, "the controls are on the cell's one line")
        fixture.mosaic.focus(CODEX)
        waitForIdle()
        assertEquals(1, count("Remove kob"), "the controls follow the focus")
    }

    @Test
    fun aCellIsReadAsAConversationWithoutLeavingTheWall() = runSkikoComposeUiTest(Size(1440f, 900f), Density(1f)) {
        wall(talking(), Drawn())
        onNodeWithContentDescription("Conversation view").performClick()
        waitForIdle()
        onNodeWithContentDescription("Conversation view").assertIsSelected()
        assertEquals(1, count("Conversation of $CLAUDE"))
        assertEquals(3, count("Terminal of "))
        onNodeWithContentDescription("Terminal view").performClick()
        waitForIdle()
        assertEquals(4, count("Terminal of "))
    }

    @Test
    fun theWallsOwnControlsAreBehindOnePress() = runSkikoComposeUiTest(Size(1440f, 900f), Density(1f)) {
        val fixture = Fixture().apply { fourPanes() }
        fixture.mosaic.remove(DOGE)
        var added = 0
        wall(fixture, Drawn()) { added++ }
        onNodeWithContentDescription(WALL).performClick()
        waitForIdle()
        onNodeWithContentDescription("3 observe streams open, no panes reshaped").assertExists()
        onNodeWithContentDescription("Save this layout on this device").performClick()
        waitForIdle()
        assertEquals(true, fixture.mosaic.saved)
        onNodeWithContentDescription(WALL).performClick()
        waitForIdle()
        onNodeWithContentDescription("Add a pane to the mosaic").performClick()
        assertEquals(1, added)
    }

    // A tab dragged narrow has no room for the switch beside its name, and still has to have one.
    @Test
    fun aNarrowCellKeepsItsViewSwitchInTheMenu() = runComposeUiTest {
        val fixture = talking()
        val info = fixture.store.herd.value.panes.first { it.id == CLAUDE }
        val asked = mutableListOf<PaneView>()
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk, Ground.Dark), LocalPaneIo provides ArtboardIo) {
                Box(Modifier.size(260.dp, 300.dp)) {
                    MosaicCell(fixture.store.pane(CLAUDE), info, null, true, Drawn(), {}, {}, onView = { asked += it })
                }
            }
        }
        waitForIdle()
        assertEquals(0, count("Conversation view"))
        onNodeWithContentDescription(WALL).performClick()
        waitForIdle()
        onNodeWithContentDescription("Show the conversation").performClick()
        assertEquals(listOf(PaneView.Conversation), asked)
    }

    @Test
    fun aHalfOfAPhoneIsReadAsAConversationAndHasNoEmptyMenu() {
        for (talks in listOf(true, false)) {
            runSkikoComposeUiTest(Size(390f, 844f), Density(1f)) {
                val fixture = if (talks) talking() else Fixture().apply { fourPanes() }
                fixture.mosaic.pair(true)
                val half = fixture.mosaic.focused!!
                setContent {
                    CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone, Ground.Dark), LocalPaneIo provides ArtboardIo) {
                        MosaicSwitcher(fixture.store, fixture.mosaic, fixture.store.herd.value, Drawn(), landscape = false, onAdd = {}, onHerd = {})
                    }
                }
                waitForIdle()
                assertEquals(if (talks) 2 else 1, count(WALL), "talks=$talks")
                if (!talks) return@runSkikoComposeUiTest
                onAllNodesWithContentDescription(WALL)[0].performClick()
                waitForIdle()
                onNodeWithContentDescription("Show the conversation").performClick()
                waitForIdle()
                assertEquals(1, count("Conversation of $half"))
            }
        }
    }
}
