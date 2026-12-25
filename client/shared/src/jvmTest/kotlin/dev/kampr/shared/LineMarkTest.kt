package dev.kampr.shared

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.LineMark
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test

@OptIn(ExperimentalTestApi::class)
class LineMarkTest {
    @Test
    fun thePaneInFrontIsMarkedAsLookedAtNowAsItsRowIs() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) { LineMark(PaneInfo(id = "n/a", nodeId = "n", agentStatus = "idle")) }
        }
        waitForIdle()
        onNodeWithContentDescription("opened lately", substring = true, useUnmergedTree = true).assertExists()
    }
}
