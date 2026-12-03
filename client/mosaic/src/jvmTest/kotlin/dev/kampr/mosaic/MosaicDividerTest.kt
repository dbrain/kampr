package dev.kampr.mosaic

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FallbackSurfaces
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private class Sized : PaneSurfaces by FallbackSurfaces {
    val sizes = HashMap<String, MutableList<IntSize>>()
    var composed = 0

    @Composable override fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier) {
        SideEffect { composed++ }
        Box(modifier.onSizeChanged { sizes.getOrPut(pane.id) { mutableListOf() } += it }.testTag(pane.id)) { BasicText(pane.id) }
    }

    @Composable override fun Conversation(pane: PaneState, info: PaneInfo?, modifier: Modifier) = Terminal(pane, info, modifier)

    @Composable override fun KeyRow(pane: PaneState, compact: Boolean, modifier: Modifier) = Unit
}

private const val N = "01JNODE"
private val IDS = listOf("$N/w1:p1", "$N/w2:p1", "$N/w3:p1")

private val LOOSE = """{"t":"herd","nodes":[{"id":"$N","name":"desk","kind":"local"}],"panes":[""" +
    IDS.joinToString(",") { """{"id":"$it","node_id":"$N","workspace":"${it.substring(8, 10)}"}""" } + "]}"

private val TAB = """{"t":"herd","nodes":[{"id":"$N","name":"desk","kind":"local"}],"panes":[
    {"id":"${IDS[0]}","node_id":"$N","workspace":"w1","tile":{"group":"$N/t","path":[{"split":"right","ratio":400}]}},
    {"id":"${IDS[1]}","node_id":"$N","workspace":"w2","tile":{"group":"$N/t","path":[{"split":"right","ratio":400,"second":true},{"split":"down","ratio":500}]}},
    {"id":"${IDS[2]}","node_id":"$N","workspace":"w3","tile":{"group":"$N/t","path":[{"split":"right","ratio":400,"second":true},{"split":"down","ratio":500,"second":true}]}}
]}"""

@OptIn(ExperimentalTestApi::class)
class MosaicDividerTest {
    private val surfaces = Sized()
    private var window by mutableStateOf(DpSize(1000.dp, 800.dp))

    private fun mosaic(herd: String, panes: Int, block: ComposeUiTest.(Fixture) -> Unit) = runComposeUiTest {
        val fixture = Fixture()
        fixture.store.accept(Wire.decode(herd) ?: error("undecodable"))
        fixture.mosaic.arrange(IDS.take(panes), stacked = false)
        ArtboardIo.sent.clear()
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk, Ground.Dark), LocalPaneIo provides ArtboardIo) {
                Box(Modifier.size(window)) {
                    MosaicScreen(fixture.store, fixture.mosaic, fixture.store.herd.value, ConnectionStatus.Live("full"), "0.1.0", surfaces, {}, {})
                }
            }
        }
        waitForIdle()
        block(fixture)
    }

    private fun ComposeUiTest.divider(what: String): SemanticsNodeInteraction = onNodeWithContentDescription(titled("Resize $what"))

    private fun titled(what: String): String = what.replace(Regex("w\\d")) { paneTitle(PaneInfo(it.value, N, workspace = it.value)) }

    private fun SemanticsNodeInteraction.state(): String = fetchSemanticsNode().config[SemanticsProperties.StateDescription]

    private fun ComposeUiTest.width(id: String): Float = onNode(androidx.compose.ui.test.hasTestTag(id)).getBoundsInRoot().let { (it.right - it.left).value }

    private fun ComposeUiTest.height(id: String): Float = onNode(androidx.compose.ui.test.hasTestTag(id)).getBoundsInRoot().let { (it.bottom - it.top).value }

    @Test
    fun aMouseDragsTheGridsDividerAndTheCellsFollow() = mosaic(LOOSE, 2) { fixture ->
        val bar = divider("w1 and w2")
        assertEquals("50 percent left, 50 percent right", bar.state())
        bar.performMouseInput {
            moveTo(center)
            press()
            moveBy(Offset(60.dp.toPx(), 0f))
            moveBy(Offset(40.dp.toPx(), 0f))
            release()
        }
        waitForIdle()
        assertEquals(600f, width(IDS[0]), 3f)
        assertEquals(400f, width(IDS[1]), 3f)
        assertEquals("60 percent left, 40 percent right", bar.state())
        assertTrue(fixture.mosaic.observers == 0 && ArtboardIo.sent.isEmpty(), "dragging a divider says nothing to any node: ${ArtboardIo.sent}")
    }

    @Test
    fun aFingerDragsTheTabsDividersWithoutTouchingTheOtherOne() = mosaic(TAB, 3) { fixture ->
        divider("w1 and w2, w3").performTouchInput {
            down(center)
            repeat(10) { moveBy(Offset(10.dp.toPx(), 0f)) }
            up()
        }
        waitForIdle()
        assertEquals(500f, width(IDS[0]), 3f)
        val tall = height(IDS[1])
        divider("w2 and w3").performTouchInput {
            down(center)
            repeat(10) { moveBy(Offset(0f, 10.dp.toPx())) }
            up()
        }
        waitForIdle()
        assertEquals(tall + 100f, height(IDS[1]), 3f)
        assertEquals(500f, width(IDS[0]), 3f)
        assertEquals(500f, fixture.mosaic.splits.ratio(tabPlace("$N/t", "r(${IDS[0]} d(${IDS[1]} ${IDS[2]}))"), "")!!.toFloat(), 3f, "kept by the tab's group")
    }

    @Test
    fun aDoubleClickResetsAndSoDoesEnterAndTheReadersAction() = mosaic(LOOSE, 2) { fixture ->
        val bar = divider("w1 and w2")
        val place = gridPlace(MosaicShape(listOf(2)), fixture.mosaic.panes)
        val resets = listOf<() -> Unit>(
            { bar.performMouseInput { doubleClick() } },
            { bar.performTouchInput { doubleClick() } },
            {
                bar.requestFocus()
                bar.performKeyInput { pressKey(Key.Enter) }
            },
            { assertTrue(bar.fetchSemanticsNode().config[SemanticsActions.CustomActions].single { it.label == "Reset this divider" }.action()) },
        )
        resets.forEachIndexed { at, reset ->
            fixture.mosaic.divide(place, "", 620)
            waitForIdle()
            assertEquals(620f, width(IDS[0]), 3f)
            reset()
            waitForIdle()
            assertEquals(500f, width(IDS[0]), 3f, "reset $at")
        }
    }

    @Test
    fun theArrowsAndAReaderMoveAFocusedDivider() = mosaic(LOOSE, 2) {
        val bar = divider("w1 and w2")
        bar.requestFocus()
        bar.performKeyInput {
            pressKey(Key.DirectionRight)
            pressKey(Key.DirectionRight)
            pressKey(Key.DirectionLeft)
            pressKey(Key.DirectionUp)
        }
        waitForIdle()
        assertEquals(524f, width(IDS[0]), 3f)
        bar.performSemanticsAction(SemanticsActions.SetProgress) { assertTrue(it(70f)) }
        waitForIdle()
        assertEquals(700f, width(IDS[0]), 3f)
    }

    @Test
    fun aDragStopsAtTheLeastSizeAndAShrunkWindowClamps() = mosaic(LOOSE, 2) {
        divider("w1 and w2").performMouseInput {
            moveTo(center)
            press()
            moveBy(Offset(900.dp.toPx(), 0f))
            release()
        }
        waitForIdle()
        assertEquals(DRAG_LEAST.width.value, width(IDS[1]), 3f)
        window = DpSize(780.dp, 800.dp)
        waitForIdle()
        assertEquals(DRAG_LEAST.width.value, width(IDS[1]), 3f, "a smaller window keeps the least size")
        window = DpSize(1000.dp, 800.dp)
        waitForIdle()
        assertEquals(760f, width(IDS[0]), 3f, "and a larger one gives the ratio back")
    }

    // The surface is what shapes text, so a drag lays it out when the divider rests and not for
    // every frame it moves.
    @Test
    fun aMovingDividerLaysASurfaceOutOnceItRests() = mosaic(LOOSE, 2) {
        mainClock.autoAdvance = false
        val sizes = surfaces.sizes.getValue(IDS[0])
        val composed = surfaces.composed
        sizes.clear()
        val bar = divider("w1 and w2")
        bar.performMouseInput {
            moveTo(center)
            press()
        }
        repeat(8) {
            bar.performMouseInput { moveBy(Offset(10.dp.toPx(), 0f)) }
            mainClock.advanceTimeByFrame()
        }
        assertEquals(emptyList(), sizes.toList(), "no layout while it moves")
        assertTrue(onNode(hasStateDescription("cell 2 of 2")).getBoundsInRoot().left.value > 560f, "the cells do follow it")
        mainClock.advanceTimeBy(400)
        assertEquals(1, sizes.size, "one when it rests: $sizes")
        bar.performMouseInput { release() }
        mainClock.advanceTimeBy(400)
        assertEquals(1, sizes.size)
        assertEquals(composed, surfaces.composed, "and a drag recomposes no surface")
    }

    @Test
    fun aPhonesTwoPanesAreDividedBothWaysUp() {
        for (landscape in listOf(false, true)) {
            runComposeUiTest {
                val fixture = Fixture()
                fixture.store.accept(Wire.decode(LOOSE) ?: error("undecodable"))
                fixture.mosaic.arrange(IDS.take(2), stacked = false)
                fixture.mosaic.pair(true)
                setContent {
                    CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone, Ground.Dark), LocalPaneIo provides ArtboardIo) {
                        Box(if (landscape) Modifier.size(840.dp, 400.dp) else Modifier.size(400.dp, 760.dp)) {
                            MosaicSwitcher(fixture.store, fixture.mosaic, fixture.store.herd.value, surfaces, landscape, {}, {})
                        }
                    }
                }
                waitForIdle()
                val (a, b) = fixture.mosaic.shown
                fun extent(id: String) = if (landscape) width(id) else height(id)
                val before = extent(a)
                divider("${a.substring(8, 10)} and ${b.substring(8, 10)}").performTouchInput {
                    down(center)
                    repeat(8) { moveBy(if (landscape) Offset(10.dp.toPx(), 0f) else Offset(0f, 10.dp.toPx())) }
                    up()
                }
                waitForIdle()
                assertEquals(before + 80f, extent(a), 3f)
                assertEquals(before - 80f, extent(b), 4f)
                fixture.mosaic.save()
                assertTrue(fixture.mosaic.saved)
            }
        }
    }

    @Test
    fun theHeaderStillReordersAndTheSurfaceStillGetsItsPresses() = mosaic(LOOSE, 2) { fixture ->
        val grip = onNodeWithContentDescription(titled("Reorder w1"))
        grip.performTouchInput {
            down(center)
            moveBy(Offset(40.dp.toPx(), 0f))
            moveBy(Offset(560.dp.toPx(), 0f))
            up()
        }
        waitForIdle()
        assertEquals(listOf(IDS[1], IDS[0]), fixture.mosaic.panes)
        assertEquals(500f, width(IDS[0]), 3f)
        onNode(androidx.compose.ui.test.hasTestTag(IDS[1])).performTouchInput {
            down(Offset(200f, 300f))
            up()
        }
        waitForIdle()
        assertEquals(IDS[1], fixture.mosaic.focused)
    }
}
