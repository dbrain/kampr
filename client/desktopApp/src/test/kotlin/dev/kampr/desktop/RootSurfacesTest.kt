package dev.kampr.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertNotEquals

@Composable
private fun Root(content: @Composable () -> Unit) {
    val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
    CompositionLocalProvider(LocalTokens provides KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Phone)), content = content)
}

// The surfaces an app is really given, wrapped the way every root wraps them: a tile of the pane map
// was blank in all three while the terminal's own drew it.
@OptIn(ExperimentalTestApi::class)
class RootSurfacesTest {
    @Test
    fun aPaneMapTileDrawsThePaneInIt() = runComposeUiTest {
        val rows = List(8) { RowDiff(it, listOf(Run(0, "line $it of the output"))) }
        val drawn = PaneState("n/p", StyleTable()).also { it.applyReset(ServerMsg.GridReset("n/p", 40, 12, rows, Cursor(0, 8, true), emptyList())) }
        setContent {
            Root { Box(Modifier.size(200.dp, 120.dp).testTag("tile")) { surfaces.Miniature(drawn, Modifier.size(200.dp, 120.dp)) } }
        }
        waitForIdle()
        val tile = onNodeWithTag("tile").captureToImage().toPixelMap()
        val ground = tile[199, 119]
        val inked = (0 until tile.height).sumOf { y -> (0 until tile.width).count { x -> tile[x, y] != ground } }
        assertNotEquals(0, inked, "the tile is blank")
    }
}
