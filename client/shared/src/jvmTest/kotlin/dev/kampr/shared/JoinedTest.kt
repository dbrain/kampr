package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.AllThemes
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.Chip
import dev.kampr.shared.ui.JoinedFlow
import dev.kampr.shared.ui.LocalSheetWide
import dev.kampr.shared.ui.SheetActions
import dev.kampr.shared.ui.picked
import dev.kampr.shared.ui.shareLines
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

@OptIn(ExperimentalTestApi::class)
class JoinedTest {
    @Test
    fun aSheetsButtonsShareOneEdgeOnAPhoneAndInADialog() {
        for (wide in listOf(false, true)) {
            runComposeUiTest {
                setContent {
                    CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone, Ground.Dark), LocalSheetWide provides wide) {
                        Column(Modifier.size(411.dp, 200.dp)) { SheetActions("Remove container", {}, onCancel = {}, danger = true) }
                    }
                }
                val cancel = onNodeWithContentDescription("Cancel").getUnclippedBoundsInRoot()
                val remove = onNodeWithContentDescription("Remove container").getUnclippedBoundsInRoot()
                assertEquals(1f, (remove.left - cancel.right).value, 0.6f, "wide: $wide")
                assertEquals(cancel.top to cancel.bottom, remove.top to remove.bottom, "wide: $wide")
                assertEquals(391f, remove.right.value, 1f, "wide: $wide")
            }
        }
    }

    @Test
    fun whatIsPickedLooksItInEveryTheme() {
        fun contrast(a: Color, b: Color): Float = (maxOf(a.luminance(), b.luminance()) + 0.05f) / (minOf(a.luminance(), b.luminance()) + 0.05f)
        for (theme in AllThemes) {
            for (ground in listOf(Ground.Dark, Ground.Light)) {
                val tokens = tokensFor(theme, TypeScale.Phone, ground)
                val (on, off) = tokens.picked(true) to tokens.picked(false)
                assertTrue(contrast(on, off) > 1.08f, "${theme.id} $ground: ${contrast(on, off)}")
                assertTrue(contrast(tokens.color.text, on) > 7f, "${theme.id} $ground reads at ${contrast(tokens.color.text, on)}")
            }
        }
    }

    @Test
    fun buttonsThatDoNotFitOneLineShareTheLinesOut() {
        val cases = listOf(
            Triple(listOf(80, 80, 80), 300, listOf(3)),
            Triple(listOf(80, 80, 80, 80), 300, listOf(2, 2)),
            Triple(listOf(80, 80, 80, 80, 80), 300, listOf(3, 2)),
            Triple(listOf(200, 60, 60), 300, listOf(1, 2)),
            Triple(emptyList(), 300, emptyList()),
        )
        for ((widths, room, lines) in cases) assertEquals(lines, shareLines(widths, 1, room).map { it.size }, "$widths in $room")
    }

    @Test
    fun aWrappedControlFillsEveryLine() = runComposeUiTest {
        val names = listOf("One", "Two", "Three", "Four", "Five")
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone, Ground.Dark)) {
                Box(Modifier.width(200.dp)) { JoinedFlow { for (name in names) Chip(name, false, {}) } }
            }
        }
        val lines = names.map { onNodeWithContentDescription(it).getUnclippedBoundsInRoot() }.groupBy { it.top }.values
        assertTrue(lines.size > 1)
        for (line in lines) {
            assertEquals(0f, line.minOf { it.left.value }, 1f)
            assertEquals(200f, line.maxOf { it.right.value }, 1f)
        }
    }
}
