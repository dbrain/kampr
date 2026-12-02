package dev.kampr.shared

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.platform.DropArea
import dev.kampr.shared.platform.LocalDropArea
import dev.kampr.shared.platform.dropArea
import dev.kampr.shared.platform.rememberDropArea
import dev.kampr.shared.theme.LocalTokens
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals

@OptIn(ExperimentalTestApi::class)
class DropLightTest {
    private fun ComposeUiTest.pixels(tag: String): Pair<Color, Color> = onNodeWithTag(tag).captureToImage().toPixelMap().let { it[1, 1] to it[it.width / 2, it.height / 2] }

    // A cell's light is the cell's: the surface inside it, which is its area too, draws none.
    @Test
    fun onlyTheAreaADragIsOverIsDrawnAsOne() = runComposeUiTest {
        val areas = mutableListOf<DropArea>()
        val tokens = phoneTokens()
        setContent {
            CompositionLocalProvider(LocalTokens provides tokens) {
                Row {
                    for (name in listOf("a", "b")) {
                        val area = rememberDropArea().also { areas += it }
                        Box(Modifier.testTag(name).size(80.dp).dropArea(area).background(Color.Black)) {
                            CompositionLocalProvider(LocalDropArea provides area) { Box(Modifier.size(40.dp).dropArea(area)) }
                        }
                    }
                }
            }
        }
        val dark = Color.Black to Color.Black
        assertEquals(dark, pixels("a"))
        runOnIdle { areas[0].over = true }
        waitForIdle()
        val (edge, wash) = pixels("a")
        assertEquals(tokens.color.accent, edge, "no edge")
        assertNotEquals(Color.Black, wash, "no wash")
        assertNotEquals(tokens.color.accent, wash, "what is under the wash cannot be read")
        assertEquals(dark, pixels("b"))
        assertEquals(wash, onNodeWithTag("a").captureToImage().toPixelMap().let { it[it.width / 4, it.height / 4] }, "washed twice")
        runOnIdle { areas[0].over = false }
        waitForIdle()
        assertEquals(dark, pixels("a"))
    }
}
