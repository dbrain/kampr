package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.ui.PaneScreenDesktop
import dev.kampr.shared.ui.PaneScreenMobile
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals

private fun pane(id: String, label: String) = PaneInfo(id = "01JNODE/$id", nodeId = "01JNODE", label = label, provider = "native")

private const val MORE = "More about this pane"

private val TAB = listOf(pane("n:a", "server"), pane("n:b", "tests"), pane("n:c", "logs"))

// A phone has room for one pane, so a tab of three is one count on its line, with the three behind it.
@OptIn(ExperimentalTestApi::class)
class PaneTabsTest {
    @Test
    fun aPhoneSaysWhichOfItsTabThisIsAndListsTheRest() = runComposeUiTest {
        val opened = mutableListOf<String>()
        var maps = 0
        val shown = TAB[1]
        setContent {
            Bars {
                Box(Modifier.size(412.dp, 900.dp)) {
                    PaneScreenMobile(
                        pane = PaneState(shown.id, StyleTable()),
                        info = shown,
                        view = PaneView.Terminal,
                        surfaces = BlankSurfaces,
                        landscape = false,
                        readOnly = false,
                        onBack = {},
                        onView = {},
                        tab = TAB,
                        onTab = { opened += it },
                        onMap = { maps++ },
                    )
                }
            }
        }
        waitForIdle()
        onNodeWithText("2/3", useUnmergedTree = true).assertExists()
        onNodeWithContentDescription(MORE, substring = true).performClick()
        waitForIdle()
        onAllNodesWithContentDescription(", in this tab", substring = true).assertCountEquals(3)
        onNodeWithContentDescription("${paneTitle(TAB[2])}, in this tab").performClick()
        waitForIdle()
        assertEquals(listOf(TAB[2].id), opened)
        onNodeWithContentDescription(MORE, substring = true).performClick()
        waitForIdle()
        onNodeWithContentDescription("Show a map of this tab's 3 panes").performClick()
        assertEquals(1, maps)
    }

    @Test
    fun aPaneAloneInItsTabHasNoCount() = runComposeUiTest {
        setContent {
            Bars {
                Box(Modifier.size(412.dp, 900.dp)) {
                    PaneScreenMobile(
                        pane = PaneState(TAB[0].id, StyleTable()),
                        info = TAB[0],
                        view = PaneView.Terminal,
                        surfaces = BlankSurfaces,
                        landscape = false,
                        readOnly = false,
                        onBack = {},
                        onView = {},
                        tab = TAB.take(1),
                    )
                }
            }
        }
        waitForIdle()
        onAllNodesWithContentDescription(MORE, substring = true).assertCountEquals(0)
    }

    @Test
    fun aDeskOffersTheWholeTabSideBySide() = runComposeUiTest {
        var sideBySide = 0
        setContent {
            Bars {
                Box(Modifier.size(1400.dp, 900.dp)) {
                    PaneScreenDesktop(
                        pane = PaneState(TAB[0].id, StyleTable()),
                        info = TAB[0],
                        view = PaneView.Terminal,
                        surfaces = BlankSurfaces,
                        readOnly = false,
                        onView = {},
                        tab = TAB,
                        onSideBySide = { sideBySide++ },
                    )
                }
            }
        }
        waitForIdle()
        onNodeWithContentDescription("${paneTitle(TAB[0])}, in this tab").assertIsSelected()
        onNodeWithContentDescription("Show this tab's 3 panes side by side").performClick()
        assertEquals(1, sideBySide)
    }
}
