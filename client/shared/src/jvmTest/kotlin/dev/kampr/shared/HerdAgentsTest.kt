package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Area
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.cohorts
import dev.kampr.shared.model.groups
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals

// docs/28: what an agent runs is the agent's, not the desk's and not the operator's fleet board.
// It sits in the machine's background area under the grant that started it.
private val NODE = NodeInfo(id = "01JNODE", name = "dev", kind = "local", online = true)

private fun run(id: String, grant: String?) = PaneInfo(
    id = "01JNODE/fleet:$id",
    nodeId = NODE.id,
    agentStatus = "working",
    title = id,
    fleet = FleetInfo(cohort = id, command = "make test", grant = grant),
)

private val HERD = Herd(
    nodes = listOf(NODE),
    panes = listOf(
        run("AGENT", "Claude on dev"),
        run("PERSON", null),
        PaneInfo(id = "01JNODE/w1:p1", nodeId = NODE.id, agent = "claude", agentStatus = "idle", title = "desk"),
    ),
)

@OptIn(ExperimentalTestApi::class)
class HerdAgentsTest {
    @Test
    fun anAgentsRunsAreItsBackgroundSessionsAndNotTheFleetBoards() = runComposeUiTest {
        val group = HERD.groups().single()
        assertEquals(listOf("01JNODE/w1:p1"), group.terminals.map { it.id })
        assertEquals(listOf("01JNODE/fleet:AGENT"), group.background.map { it.id })
        assertEquals(listOf("PERSON"), HERD.cohorts().map { it.id })

        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(420.dp, 1200.dp)) {
                    HerdPortrait(
                        HERD,
                        ConnectionStatus.Live("full"),
                        0.0,
                        12.0,
                        emptyList(),
                        {},
                        null,
                        folds = Folds().showing(NODE.id, Area.Background),
                    )
                }
            }
        }
        onNodeWithContentDescription("Background sessions, 1").assertExists()
        onNodeWithContentDescription("Agent Claude on dev").assertExists()
    }
}
