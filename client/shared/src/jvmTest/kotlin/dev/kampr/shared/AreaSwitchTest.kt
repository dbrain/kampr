package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import dev.kampr.shared.model.Area
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.Herd
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.HerdLandscape
import dev.kampr.shared.ui.HerdLook
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.ManageIo
import dev.kampr.shared.ui.MenuAnchor
import dev.kampr.shared.ui.OnArea
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NOW = 1_794_220_000_000.0

private val HERD = (
    Wire.decode(
        """{"t":"herd","nodes":[
          {"id":"A","name":"workstation","kind":"local","online":true,"native":true,"docker":true,"containers":[
            {"id":"c1","name":"postgres","image":"p","state":"running"},
            {"id":"c2","name":"redis","image":"r","state":"running"}]},
          {"id":"B","name":"build-server-frankfurt","kind":"peer","online":true,"native":true}],
         "panes":[
          {"id":"A/n:1","node_id":"A","provider":"native","label":"build","agent_status":"idle"},
          {"id":"A/m:1","node_id":"A","provider":"muffit","agent":"muffit","label":"wake","agent_status":"working"},
          {"id":"B/n:1","node_id":"B","provider":"native","label":"shell","agent_status":"idle"}]}""",
    ) as ServerMsg.Herd
    ).let { Herd(it.nodes, it.panes, known = true) }

private object Manages : ManageIo {
    override val enabled = true
    override fun openNew(paneId: String?) = Unit
    override fun openActions(paneId: String) = Unit
    override fun openMenu(paneId: String, at: MenuAnchor?) = Unit
}

@Composable
private fun Herded(layout: HerdLook, folds: Folds = Folds(), onArea: OnArea = { _, _ -> }) {
    val live = ConnectionStatus.Live("full")
    CompositionLocalProvider(LocalManage provides Manages) {
        when (layout) {
            HerdLook.Portrait -> HerdPortrait(HERD, live, { NOW }, { 4.0 }, emptyList(), {}, null, folds = folds, onArea = onArea)
            HerdLook.Landscape -> HerdLandscape(HERD, live, { NOW }, { 4.0 }, emptyList(), {}, null, folds = folds, onArea = onArea)
            HerdLook.Sidebar -> HerdSidebar(HERD, live, { NOW }, { 4.0 }, emptyList(), null, "this device", "paired", {}, {}, folds = folds, onArea = onArea)
        }
    }
}

private val SEGMENTS = listOf("Terminals", "Containers, 2 running", "Background sessions, 1")
private val CONTROLS = SEGMENTS + listOf("New Kampr session on workstation", "More for workstation")

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.bounds(label: String): DpRect = onNodeWithContentDescription(label).getUnclippedBoundsInRoot()

@OptIn(ExperimentalTestApi::class)
class AreaSwitchTest {
    private fun drawn(layout: HerdLook, width: Int, block: ComposeUiTest.() -> Unit) = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(width.dp, 800.dp)) { Herded(layout) }
            }
        }
        block()
    }

    @Test
    fun aFingerHasRoomForEverySegmentAndNoTwoOverlap() {
        for ((layout, width) in listOf(HerdLook.Portrait to 360, HerdLook.Portrait to 412, HerdLook.Landscape to 800)) {
            drawn(layout, width) {
                val spots = CONTROLS.map { it to bounds(it) }
                for ((label, at) in spots) {
                    assertTrue(at.width >= 32.dp && at.height >= 40.dp, "$layout: $label is ${at.width} x ${at.height}")
                }
                for ((left, right) in spots.zipWithNext()) {
                    assertTrue(left.second.right <= right.second.left, "$layout: ${left.first} runs into ${right.first}")
                }
            }
        }
    }

    @Test
    fun theSwitchSharesTheLineOfTheControlsBesideIt() {
        for ((layout, width) in listOf(HerdLook.Portrait to 360, HerdLook.Landscape to 800, HerdLook.Sidebar to 296)) {
            drawn(layout, width) {
                val spots = CONTROLS.map { bounds(it) }
                assertEquals(1, spots.map { it.top to it.bottom }.distinct().size, "$layout: $spots")
            }
        }
    }

    @Test
    fun theSegmentsAndTheControlsAfterThemSitClose() {
        for ((layout, width) in listOf(HerdLook.Portrait to 360, HerdLook.Landscape to 800, HerdLook.Sidebar to 296)) {
            drawn(layout, width) {
                val segments = SEGMENTS.map { bounds(it) }
                for ((left, right) in segments.zipWithNext()) assertEquals(left.right, right.left, "$layout: the switch is in pieces")
                assertTrue(segments.first().width <= 34.dp, "$layout: an icon alone takes ${segments.first().width}")
                val (add, more) = CONTROLS.takeLast(2).map { bounds(it) }
                val apart = (more.left + more.right) / 2 - (add.left + add.right) / 2
                assertTrue(apart <= 32.dp, "$layout: + and … are $apart apart")
            }
        }
    }

    // The picked segment is a pill on a ground that runs under all of them, which is what says one switch.
    @Test
    fun theSegmentsShareOneGround() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(360.dp, 800.dp)) { Herded(HerdLook.Portrait, Folds().showing("A", Area.Containers)) }
            }
        }
        val pixels = onRoot().captureToImage().toPixelMap()
        val outside = with(density) {
            val at = bounds(SEGMENTS[0])
            pixels[(at.left - 8.dp).roundToPx(), ((at.top + at.bottom) / 2 - 9.dp).roundToPx()]
        }
        val (first, picked, last) = SEGMENTS.map {
            with(density) {
                val at = bounds(it)
                pixels[(at.right - 10.dp).roundToPx(), ((at.top + at.bottom) / 2 - 9.dp).roundToPx()]
            }
        }
        assertEquals(first, last)
        assertTrue(first != outside, "an unpicked segment has no ground of its own")
        assertTrue(picked != first, "the picked segment is not raised")
    }

    @Test
    fun theSidebarSwitchLeavesTheRowToTheMachinesName() = drawn(HerdLook.Sidebar, 296) {
        val spots = SEGMENTS.map { bounds(it) }
        val wide = spots.last().right - spots.first().left
        assertTrue(wide <= 96.dp, "the switch is $wide of a 270 dp row")
    }

    @Test
    fun theSegmentShownIsTheSelectedOneAndPickingAnotherAsksForIt() = runComposeUiTest {
        val asked = mutableListOf<Area>()
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(296.dp, 800.dp)) {
                    Herded(HerdLook.Sidebar, Folds().showing("A", Area.Containers)) { _, area -> asked += area }
                }
            }
        }
        val selected = SEGMENTS.filter {
            onNodeWithContentDescription(it).fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected) == true
        }
        assertEquals(listOf(SEGMENTS[1]), selected)
        for (segment in SEGMENTS) onNodeWithContentDescription(segment).performClick()
        assertEquals(Area.entries.toList(), asked)
    }

    @Test
    fun theSwitchRendersAtEveryWidthInBothGrounds() {
        for (ground in Ground.entries) {
            for ((layout, width, height) in listOf(
                Triple(HerdLook.Portrait, 360, 480),
                Triple(HerdLook.Landscape, 800, 360),
                Triple(HerdLook.Sidebar, 296, 480),
            )) {
                render(
                    width.dp,
                    height.dp,
                    themeOf("soft"),
                    if (layout == HerdLook.Sidebar) TypeScale.Desk else TypeScale.Phone,
                    File("build/artboards/areas-${layout.name.lowercase()}-${ground.name.lowercase()}.png"),
                    ground = ground,
                ) { Herded(layout, Folds().showing("A", Area.Containers)) }
            }
        }
    }
}
