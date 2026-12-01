package dev.kampr.mosaic

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SkikoComposeUiTest
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.v2.runSkikoComposeUiTest
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.tabOf
import dev.kampr.shared.model.tileTree
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalGround
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneMapScreen
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.Wire
import dev.kampr.terminal.TerminalSurfaces
import org.jetbrains.skia.EncodedImageFormat
import org.jetbrains.skia.Image
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

private val OUT_DIR = File("build/artboards/splits")

@OptIn(ExperimentalTestApi::class)
private fun shoot(
    name: String,
    width: Int,
    height: Int,
    density: Float,
    ground: Ground,
    scale: TypeScale,
    bars: SafeArea = SafeArea(0.dp, 0.dp),
    act: SkikoComposeUiTest.() -> Unit = {},
    content: @Composable () -> Unit,
) {
    runSkikoComposeUiTest(Size(width * density, height * density), Density(density)) {
        mainClock.autoAdvance = false
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokensFor(themeOf("soft"), scale, ground),
                LocalGround provides ground,
                LocalSafeArea provides bars,
                LocalPaneIo provides ArtboardIo,
            ) { Box(Modifier.fillMaxSize()) { content() } }
        }
        mainClock.advanceTimeBy(800)
        act()
        val file = File(OUT_DIR, "$name.png")
        file.parentFile.mkdirs()
        file.writeBytes(requireNotNull(Image.makeFromBitmap(captureToImage().asSkiaBitmap()).encodeToData(EncodedImageFormat.PNG)).bytes)
        assertTrue(file.length() > 0)
    }
}

private val NODE_ID = HUB
private val TAB_IDS = listOf("$NODE_ID/n:a", "$NODE_ID/n:b", "$NODE_ID/n:c", "$NODE_ID/n:d")

private fun tabHerd(panes: Int): String {
    val halves = { second: Boolean -> if (second) ""","second":true""" else "" }
    val one = { at: Int, second: Boolean, ratio: Int, way: String -> """{"split":"$way","ratio":$ratio${halves(second)}}""" }
    val paths = when (panes) {
        2 -> listOf(one(0, false, 550, "right"), one(0, true, 550, "right"))

        3 -> listOf(
            one(0, false, 550, "right"),
            one(0, true, 550, "right") + "," + one(1, false, 500, "down"),
            one(0, true, 550, "right") + "," + one(1, true, 500, "down"),
        )

        else -> listOf(
            one(0, false, 550, "right") + "," + one(1, false, 640, "down"),
            one(0, true, 550, "right") + "," + one(1, false, 500, "down"),
            one(0, true, 550, "right") + "," + one(1, true, 500, "down"),
            one(0, false, 550, "right") + "," + one(1, true, 640, "down"),
        )
    }
    val agents = listOf("claude" to "blocked", "codex" to "working", "claude" to "done", "" to "idle")
    val names = listOf("kampr", "kob", "sungrow", "doge")
    return """{"t":"herd","nodes":[{"id":"$NODE_ID","name":"comingclean","kind":"local"}],"panes":[""" +
        paths.mapIndexed { at, path ->
            val provider = if (at == 3) "muffit" else "native"
            """{"id":"${TAB_IDS[at]}","node_id":"$NODE_ID","provider":"$provider","workspace":"kampr","label":"${names[at]}","tab":"build","cols":${if (at == 0) 74 else 80},"rows":${tall(panes, at)},"agent":"${agents[at].first}","agent_status":"${agents[at].second}","tile":{"group":"$NODE_ID/k:a","path":[$path]}}"""
        }.joinToString(",") + "]}"
}

private fun tall(panes: Int, at: Int): Int = if (panes == 2 || (panes == 3 && at == 0)) 36 else 18

private fun mapped(panes: Int) = Fixture().apply {
    store.accept(Wire.decode(tabHerd(panes)) ?: error("undecodable"))
    val lines = listOf(CLAUDE_LINES, CODEX_LINES, SUNGROW_LINES)
    for (at in 0 until minOf(panes, 3)) paint(TAB_IDS[at], if (at == 0) 74 else 80, tall(panes, at), lines[at])
    if (panes > 3) {
        store.accept(
            ServerMsg.Convo(TAB_IDS[3], null, false, listOf(Turn("1", blocks = listOf(Block.Md("All three checks pass. Shall I open the pull request?"))))),
        )
    }
}

@OptIn(ExperimentalTestApi::class)
class SplitGalleryArtboardTest {
    private fun SkikoComposeUiTest.onDivider(act: androidx.compose.ui.test.MouseInjectionScope.() -> Unit) {
        onAllNodes(hasContentDescription("Resize ", substring = true)).onFirst().performMouseInput(act)
        mainClock.advanceTimeBy(400)
    }

    @Test
    fun theDividersRenderIdleHoveredAndDragged() {
        val acts = listOf<Pair<String, SkikoComposeUiTest.() -> Unit>>(
            "idle" to {},
            "hover" to { onDivider { moveTo(center) } },
            "drag" to {
                onDivider {
                    moveTo(center)
                    press()
                    moveBy(Offset(60f, 30f))
                    moveBy(Offset(60f, 30f))
                }
            },
        )
        for (panes in 2..4) {
            for ((state, act) in acts) {
                for (ground in if (panes == 3) Ground.entries else listOf(Ground.Dark)) {
                    val fixture = Fixture().apply {
                        fourPanes()
                        listOf(DOGE, SUNGROW).take(4 - panes).forEach(mosaic::remove)
                        mosaic.focus(CLAUDE)
                    }
                    shoot("mosaic-$panes-$state-${ground.name.lowercase()}", 1440, 900, 1f, ground, TypeScale.Desk, act = act) {
                        MosaicScreen(fixture.store, fixture.mosaic, fixture.store.herd.value, ConnectionStatus.Live("full"), "0.1.0", TerminalSurfaces(), {}, {})
                    }
                }
            }
        }
    }

    @Test
    fun thePhonesPairHasOneToo() {
        for (landscape in listOf(false, true)) {
            val fixture = Fixture().apply {
                fourPanes()
                mosaic.pair(true)
            }
            val bars = if (landscape) SafeArea(top = 24.dp, bottom = 0.dp, right = 48.dp) else SafeArea(top = 32.dp, bottom = 24.dp)
            shoot("pair-${if (landscape) "landscape" else "portrait"}", if (landscape) 844 else 390, if (landscape) 390 else 844, 2f, Ground.Dark, TypeScale.Phone, bars) {
                MosaicSwitcher(fixture.store, fixture.mosaic, fixture.store.herd.value, TerminalSurfaces(), landscape, {}, {})
            }
        }
    }

    @Test
    fun theMapRendersBothWaysUpOnBothGrounds() {
        for (panes in 2..4) {
            for (landscape in listOf(false, true)) {
                for (ground in Ground.entries) {
                    for (zoom in if (panes == 3 && ground == Ground.Dark) listOf(0f, 0.5f) else listOf(0f)) {
                        val fixture = mapped(panes)
                        val tab = fixture.store.herd.value.tabOf(TAB_IDS[0])
                        val bars = if (landscape) SafeArea(top = 24.dp, bottom = 0.dp, right = 48.dp) else SafeArea(top = 44.dp, bottom = 34.dp)
                        val name = "map-$panes-${if (landscape) "landscape" else "portrait"}-${ground.name.lowercase()}${if (zoom > 0f) "-zooming" else ""}"
                        shoot(name, if (landscape) 844 else 390, if (landscape) 390 else 844, 2f, ground, TypeScale.Phone, bars) {
                            PaneMapScreen(tab, tileTree(tab)!!, TAB_IDS[1], fixture.store, TerminalSurfaces(), { zoom }, {}, {})
                        }
                    }
                }
            }
        }
    }
}
