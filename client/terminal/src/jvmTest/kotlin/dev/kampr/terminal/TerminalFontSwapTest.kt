package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.platform.Font
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Style
import dev.kampr.terminal.view.TerminalView
import org.jetbrains.skia.Image
import java.io.File
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue

private const val PANE = "n/w1:p1"

private fun terminalFamily(set: String): FontFamily {
    fun face(style: String, weight: FontWeight, slant: FontStyle = FontStyle.Normal) = Font(
        "$set-$style",
        File("../shared/src/commonMain/composeResources/font/terminal${set}_$style.ttf").readBytes(),
        weight,
        slant,
    )
    return FontFamily(
        face("regular", FontWeight.W400),
        face("bold", FontWeight.W700),
        face("italic", FontWeight.W400, FontStyle.Italic),
        face("bolditalic", FontWeight.W700, FontStyle.Italic),
    )
}

private fun tokens(set: String): KamprTokens {
    val fonts = tokensFor(SoftTheme, TypeScale.Desk).fonts.copy(terminal = terminalFamily(set))
    val spec = tokensFor(SoftTheme, TypeScale.Desk, Ground.Dark).spec
    return KamprTokens(spec, fonts, typography(fonts, spec.label, TypeScale.Desk))
}

private val SCREEN = listOf(
    "┌─ kampr ─────────────────┬───────────────┐",
    "│ ❯ cargo test --all      │ ✓ 142 passed  │",
    "│ 0O 1lI {}[] => != ->    │ ✗ 1 failed 🎧 │",
    "├─────────────────────────┼───────────────┤",
    "│ ██████████▌░░▒▒▓▓       │  main ⎇     │",
    "└─────────────────────────┴───────────────┘",
)

private fun pane() = PaneState(PANE, StyleTable()).apply {
    styles.append(0, listOf(Style(), Style(bold = true), Style(italic = true), Style(bold = true, italic = true)))
    applyReset(
        ServerMsg.GridReset(
            pane = PANE,
            cols = 60,
            rows = 12,
            rowsData = SCREEN.mapIndexed { index, text -> RowDiff(index, listOf(Run(0, text))) } +
                (0..3).map { RowDiff(7 + it, listOf(Run(it, "the quick brown fox 0123456789 fi -> ==="))) },
            cursor = Cursor(0, 11, true),
            links = emptyList(),
        ),
    )
}

@OptIn(ExperimentalTestApi::class)
class TerminalFontSwapTest {
    @Test
    fun anOpenTerminalIsRedrawnInTheFontPickedUnderIt() = runComposeUiTest {
        val faces = mapOf("mono" to tokens("mono"), "hack" to tokens("hack"))
        var set by mutableStateOf("mono")
        val pane = pane()
        val session = PaneSession(PANE)
        setContent {
            CompositionLocalProvider(
                LocalTokens provides faces.getValue(set),
                LocalPaneIo provides HushIo,
                LocalConnectionStatus provides ConnectionStatus.Live("full"),
            ) {
                Box(Modifier.size(600.dp, 360.dp)) { TerminalView(pane, session, HushIo, Modifier.fillMaxSize()) }
            }
        }
        fun shot(name: String): Pair<Float, IntArray> {
            waitForIdle()
            val image = onRoot().captureToImage()
            val pixels = image.toPixelMap().buffer.copyOf()
            val out = File(OUT, "terminal-font-$name.png")
            out.parentFile.mkdirs()
            out.writeBytes(
                Image.makeFromBitmap(image.asSkiaBitmap()).encodeToData()!!.bytes,
            )
            return session.grid.cellHeight / session.grid.cellWidth to pixels
        }
        val (tall, first) = shot("jetbrains")
        set = "hack"
        val (squat, second) = shot("hack")
        assertTrue(abs(tall - 1.32f / 0.6f) < 0.12f, "JetBrains Mono's cell is $tall")
        assertTrue(abs(squat - 2384f / 1233f) < 0.12f, "Hack's cell is $squat")
        assertNotEquals(first.toList(), second.toList())
        set = "mono"
        val (again, third) = shot("jetbrains")
        assertEquals(tall, again)
        fun apart(a: IntArray, b: IntArray) = a.indices.count { a[it] != b[it] }
        assertTrue(apart(first, third) * 20 < apart(first, second), "the way back is the same picture")
    }
}
