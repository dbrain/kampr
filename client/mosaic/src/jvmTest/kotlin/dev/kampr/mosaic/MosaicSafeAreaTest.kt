package dev.kampr.mosaic

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.LocalPaneChrome
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.terminal.TerminalSurfaces
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

// A gesture handle's worth of system furniture, and a status bar's — the API 37 AVD's own numbers.
// Rotated, the three-button navigation bar goes to one end of the screen and the cutout to the
// other, which is the case a top-and-bottom fixture cannot see at all.
private val BARS = SafeArea(top = 32.dp, bottom = 46.dp, left = 24.dp, right = 48.dp)

private fun testTokens() = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
    .let { KamprTokens(SoftTheme, it, typography(it, SoftTheme.label, TypeScale.Phone)) }

// The real terminal underneath, with the one number it is told about the chrome above it read back
// out. A stub surface would prove the bar moved and nothing about the grid the bar sits on.
private class ChromeProbe(private val inner: PaneSurfaces = TerminalSurfaces()) : PaneSurfaces by inner {
    var top: Dp? = null
    var bottom: Dp? = null
    val bottoms = HashMap<String, Dp>()
    val bounds = HashMap<String, Rect>()

    @Composable
    override fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier) {
        top = LocalPaneChrome.current?.top
        bottom = LocalSafeArea.current.bottom
        bottoms[pane.id] = LocalSafeArea.current.bottom
        inner.Terminal(pane, info, modifier.onGloballyPositioned { bounds[pane.id] = it.boundsInRoot() })
    }

    @Composable
    override fun Conversation(pane: PaneState, info: PaneInfo?, modifier: Modifier) = inner.Conversation(pane, info, modifier)

    @Composable
    override fun KeyRow(pane: PaneState, compact: Boolean, modifier: Modifier) = inner.KeyRow(pane, compact, modifier)

    @Composable
    override fun Zoom(pane: PaneState, modifier: Modifier) = inner.Zoom(pane, modifier)
}

// The switcher's own bar: the back arrow and the trailing cluster sit at the very top of it, and
// the pane chips at the bottom. Anything between the two clears a 32 dp bar either way.
private val BAR_CONTROLS = listOf(
    "Back to the herd",
    "Add a pane to the mosaic",
    "Remove ",
    "Show ",
)

// The caps on the bottom row of the key row, in both layouts.
private val LAST_ROW = listOf("End", "Left arrow", "Down arrow", "Right arrow")

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.boundsOf(labels: List<String>) = labels
    .flatMap { onAllNodesWithContentDescription(it, substring = true).fetchSemanticsNodes() }
    .map { it.boundsInRoot }
    .also { assertTrue(it.isNotEmpty(), "none of $labels is on this screen, so nothing was measured") }

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.switcher(landscape: Boolean, probe: ChromeProbe, focus: String? = null) {
    val fixture = Fixture().apply { fourPanes() }
    if (focus != null) {
        fixture.mosaic.pair(true)
        fixture.mosaic.focus(focus)
    }
    setContent {
        CompositionLocalProvider(
            LocalTokens provides testTokens(),
            LocalPaneIo provides ArtboardIo,
            LocalSafeArea provides BARS,
        ) {
            Box(Modifier.fillMaxSize()) {
                MosaicSwitcher(
                    store = fixture.store,
                    mosaic = fixture.mosaic,
                    herd = fixture.store.herd.value,
                    surfaces = probe,
                    landscape = landscape,
                    onHerd = {},
                    onAdd = {},
                )
            }
        }
    }
    waitForIdle()
}

// The switcher is the mosaic on a phone and it wears no bottom navigation, so nothing else was
// holding its key row off the gesture handle and nothing at all was holding its bar off the clock.
@OptIn(ExperimentalTestApi::class)
class MosaicSafeAreaTest {
    @Test
    fun theSwitcherBarClearsTheStatusBarAndTheTerminalKnowsItMoved() {
        for (landscape in listOf(false, true)) {
            runComposeUiTest {
                val probe = ChromeProbe()
                switcher(landscape, probe)
                val bar = boundsOf(BAR_CONTROLS)
                assertTrue(
                    with(density) { bar.minOf { it.top }.toDp() } >= BARS.top,
                    "landscape=$landscape: the switcher's bar starts at " +
                        "${with(density) { bar.minOf { it.top }.toDp() }}, inside the ${BARS.top} " +
                        "the system draws the status bar in",
                )
                // The bar floats over the grid and the grid insets its scrollable content by
                // whatever the bar takes. Moving the bar down without telling the terminal hides
                // a row behind it with no scroll left to reach it.
                val inset = assertNotNull(probe.top, "the terminal was never told what the bar takes")
                assertTrue(
                    with(density) { inset.toPx() } >= bar.maxOf { it.bottom },
                    "landscape=$landscape: the terminal insets $inset but the bar reaches " +
                        "${with(density) { bar.maxOf { it.bottom }.toDp() }}",
                )
            }
        }
    }

    // The desktop mosaic stacks its bars rather than floating them, and a tablet has the same two
    // strips of system furniture a phone does.
    @Test
    fun theDesktopMosaicBarsClearBothSystemBars() = runComposeUiTest {
        val fixture = Fixture().apply { fourPanes() }
        setContent {
            CompositionLocalProvider(
                LocalTokens provides testTokens(),
                LocalPaneIo provides ArtboardIo,
                LocalSafeArea provides BARS,
            ) {
                Box(Modifier.fillMaxSize()) {
                    MosaicScreen(
                        store = fixture.store,
                        mosaic = fixture.mosaic,
                        herd = fixture.store.herd.value,
                        connectionStatus = ConnectionStatus.Live("full"),
                        build = "0.1.0",
                        surfaces = TerminalSurfaces(),
                        onHerd = {},
                        onAdd = {},
                    )
                }
            }
        }
        waitForIdle()
        val screen = onRoot().getUnclippedBoundsInRoot()
        val top = with(density) { boundsOf(listOf("Add pane", "Save layout", "Saved on this device")).minOf { it.top }.toDp() }
        assertTrue(top >= BARS.top, "the mosaic bar starts at $top, inside the ${BARS.top} status bar")
        val bottom = with(density) {
            boundsOf(listOf("observe streams open")).maxOf { it.bottom }.toDp()
        }
        assertTrue(
            bottom <= screen.bottom - BARS.bottom,
            "the mosaic status row reaches $bottom of ${screen.bottom}, inside the ${BARS.bottom} " +
                "the system draws its gesture handle in",
        )
    }

    // A cell is not the bottom of the window — the status row is — so a terminal in one owes
    // nothing at its own bottom edge, and the switcher, which has no status row, owes the handle.
    // Both, or "the mosaic never pays" and "the mosaic always pays" would each pass half of it.
    @Test
    fun aDesktopCellLeavesTheHandleToTheStatusRowAndTheSwitcherPaysItItself() {
        runComposeUiTest {
            val probe = ChromeProbe()
            val fixture = Fixture().apply { fourPanes() }
            setContent {
                CompositionLocalProvider(
                    LocalTokens provides testTokens(),
                    LocalPaneIo provides ArtboardIo,
                    LocalSafeArea provides BARS,
                ) {
                    Box(Modifier.fillMaxSize()) {
                        MosaicScreen(
                            store = fixture.store,
                            mosaic = fixture.mosaic,
                            herd = fixture.store.herd.value,
                            connectionStatus = ConnectionStatus.Live("full"),
                            build = "0.1.0",
                            surfaces = probe,
                            onHerd = {},
                            onAdd = {},
                        )
                    }
                }
            }
            waitForIdle()
            assertEquals(0.dp, probe.bottom, "a cell above the status row was told to pay the handle")
        }
        runComposeUiTest {
            val probe = ChromeProbe()
            switcher(landscape = false, probe = probe)
            assertEquals(BARS.bottom, probe.bottom, "the switcher has nothing under it and must pay")
        }
    }

    // The bar above the grid and the status row below it both paid for the side bars, and the grid
    // between them spanned the whole window — so in landscape the outermost cell's Remove sat
    // underneath the navigation buttons.
    @Test
    fun theMosaicGridKeepsItsCellControlsOutOfASideNavigationBar() = runComposeUiTest {
        val fixture = Fixture().apply { fourPanes() }
        setContent {
            CompositionLocalProvider(
                LocalTokens provides testTokens(),
                LocalPaneIo provides ArtboardIo,
                LocalSafeArea provides BARS,
            ) {
                Box(Modifier.fillMaxSize()) {
                    MosaicScreen(
                        store = fixture.store,
                        mosaic = fixture.mosaic,
                        herd = fixture.store.herd.value,
                        connectionStatus = ConnectionStatus.Live("full"),
                        build = "0.1.0",
                        surfaces = TerminalSurfaces(),
                        onHerd = {},
                        onAdd = {},
                    )
                }
            }
        }
        waitForIdle()
        val screen = onRoot().getUnclippedBoundsInRoot()
        val controls = boundsOf(listOf("Remove "))
        val left = with(density) { controls.minOf { it.left }.toDp() }
        val right = with(density) { controls.maxOf { it.right }.toDp() }
        assertTrue(left >= BARS.left, "a cell control starts at $left, inside the ${BARS.left} left bar")
        assertTrue(
            right <= screen.right - BARS.right,
            "a cell control reaches $right of ${screen.right}, inside the ${BARS.right} right bar",
        )
    }

    @Test
    fun theSwitcherKeyRowClearsTheGestureHandle() {
        for (landscape in listOf(false, true)) {
            runComposeUiTest {
                switcher(landscape, ChromeProbe())
                val screen = onRoot().getUnclippedBoundsInRoot()
                val lowest = with(density) { boundsOf(LAST_ROW).maxOf { it.bottom }.toDp() }
                assertTrue(
                    lowest <= screen.bottom - BARS.bottom,
                    "landscape=$landscape: the key row reaches $lowest of ${screen.bottom}, " +
                        "inside the ${BARS.bottom} the system draws its gesture handle in",
                )
            }
        }
    }

    // Two cells under the bar, in both orientations and with the focus in either: the bar clears
    // the clock, the cells start under the bar, their controls clear the side bars, and the key row
    // clears the handle wherever the focus put it.
    @Test
    fun aPairedSwitcherKeepsEveryGuarantee() {
        for (landscape in listOf(false, true)) {
            for (focus in listOf(CLAUDE, CODEX)) {
                runComposeUiTest {
                    val probe = ChromeProbe()
                    switcher(landscape, probe, focus)
                    val at = "landscape=$landscape focus=$focus"
                    val screen = onRoot().getUnclippedBoundsInRoot()
                    val bar = boundsOf(listOf("Back to the herd", "Show "))
                    assertTrue(with(density) { bar.minOf { it.top }.toDp() } >= BARS.top, "$at: bar under the clock")
                    assertEquals(setOf(CLAUDE, CODEX), probe.bounds.keys, at)
                    val (first, second) = listOf(CLAUDE, CODEX).map { probe.bounds.getValue(it) }
                    assertTrue(!first.overlaps(second) && first.width > 0f && first.height > 0f, "$at: $first and $second overlap")
                    for ((pane, cell) in probe.bounds) {
                        assertTrue(cell.top >= bar.maxOf { it.bottom }, "$at: $pane starts under the bar")
                    }
                    val controls = boundsOf(listOf("Remove "))
                    val left = with(density) { controls.minOf { it.left }.toDp() }
                    val right = with(density) { controls.maxOf { it.right }.toDp() }
                    assertTrue(left >= BARS.left, "$at: a control starts at $left, inside the left bar")
                    assertTrue(right <= screen.right - BARS.right, "$at: a control reaches $right, inside the right bar")
                    val lowest = with(density) { boundsOf(LAST_ROW).maxOf { it.bottom }.toDp() }
                    assertTrue(lowest <= screen.bottom - BARS.bottom, "$at: the key row reaches $lowest, inside the handle")
                }
            }
        }
    }

    // In portrait the top cell ends at the bottom one, which ends at the window: only the second
    // owes the handle, whichever of them holds the focus.
    @Test
    fun onlyThePairedCellThatEndsAtTheWindowPaysTheHandle() {
        for (focus in listOf(CLAUDE, CODEX)) {
            runComposeUiTest {
                val probe = ChromeProbe()
                switcher(landscape = false, probe = probe, focus = focus)
                assertEquals(mapOf(CLAUDE to 0.dp, CODEX to BARS.bottom), probe.bottoms.toMap(), "focus=$focus")
            }
        }
    }
}
