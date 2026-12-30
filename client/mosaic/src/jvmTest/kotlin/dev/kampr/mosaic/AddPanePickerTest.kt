package dev.kampr.mosaic

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import dev.kampr.shared.model.Heat
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.Sections
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals

private fun tokens() = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
    .let { KamprTokens(SoftTheme, it, typography(it, SoftTheme.label, TypeScale.Desk)) }

@OptIn(ExperimentalTestApi::class)
class AddPanePickerTest {
    private fun named(id: String) = PaneInfo(id = "n/$id", nodeId = "n", label = id)

    private val herd = Herd(nodes = listOf(NodeInfo("n", "shed", "local", true)), panes = listOf("tides", "notes", "imports", "bulk").map(::named))
    private val sections = Sections(regulars = listOf("n/tides", "n/notes"), moved = listOf("n/imports"))

    @Test
    fun itOffersTheSidebarsSectionsLessWhatIsOnTheWall() = runComposeUiTest {
        val picked = mutableListOf<String>()
        setContent {
            CompositionLocalProvider(LocalTokens provides tokens()) {
                AddPanePicker(herd, sections, { Heat.Recent }, 0.0, Breakpoint.Desktop, listOf("n/notes"), full = false, onPick = { picked += it }, onDismiss = {})
            }
        }
        waitForIdle()
        for (said in listOf("Regulars", "Moved since you looked", "Other sessions", "tides", "bulk")) onNodeWithText(said, substring = true).assertIsDisplayed()
        assertEquals(0, onAllNodesWithText("notes", substring = true).fetchSemanticsNodes().size)
        assertEquals(0, onAllNodesWithText("Gone quiet").fetchSemanticsNodes().size)
        onNodeWithContentDescription("Add imports", substring = true).performClick()
        assertEquals(listOf("n/imports"), picked)
    }

    @Test
    fun aFullWallOffersNothing() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides tokens()) {
                AddPanePicker(herd, sections, { Heat.Recent }, 0.0, Breakpoint.Portrait, listOf("n/notes"), full = true, onPick = {}, onDismiss = {})
            }
        }
        waitForIdle()
        onNodeWithText("remove a pane first", substring = true).assertIsDisplayed()
        assertEquals(0, onAllNodesWithText("tides", substring = true).fetchSemanticsNodes().size)
    }
}
