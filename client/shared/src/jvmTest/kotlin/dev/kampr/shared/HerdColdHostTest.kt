package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.wire.NodeInfo
import kotlin.test.Test

// The screen a host with no panes opens on, whatever its herdr is doing.
private val COLD = NodeInfo(id = "01JCOLD", name = "coldbox", kind = "local", online = false)
private val LIVE = NodeInfo(id = "01JLIVE", name = "comingclean", kind = "local", online = true)

@OptIn(ExperimentalTestApi::class)
class HerdColdHostTest {
    private fun herdOf(vararg nodes: NodeInfo) = Herd(nodes = nodes.toList(), panes = emptyList())

    @Test
    fun anEmptyHerdWhoseHerdrIsStoppedSaysNothingIsRunning() = runComposeUiTest {
        setContent {
            Themed {
                Box(Modifier.size(420.dp, 900.dp)) {
                    HerdPortrait(herdOf(COLD), ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), {}, null)
                }
            }
        }
        onNodeWithContentDescription("nothing running on this machine", substring = true).assertExists()
    }

    @Test
    fun anEmptyHerdWhoseHerdrIsRunningStillSaysThereIsNothingOnIt() = runComposeUiTest {
        setContent {
            Themed {
                Box(Modifier.size(420.dp, 900.dp)) {
                    HerdPortrait(herdOf(LIVE), ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), {}, null)
                }
            }
        }
        onNodeWithContentDescription("nothing running on this machine", substring = true).assertExists()
    }
}

@Composable
private fun Themed(content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalTokens provides phoneTokens(), content = content)
}
