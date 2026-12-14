package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Area
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Fold
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.asPane
import dev.kampr.shared.model.cohorts
import dev.kampr.shared.model.groups
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.HerdLandscape
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.HistoryEntry
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

// docs/28: what an agent runs is the agent's, not the desk's and not the operator's fleet board.
// It sits in the machine's background area, one fold per agent: its grant and the session label
// of the socket that started the run, with how many of its runs are still going.
private val NODE = NodeInfo(id = "01JNODE", name = "dev", kind = "local", online = true)
private const val GRANT = "Claude on dev"

private fun run(id: String, grant: String?, label: String? = null, state: String = "running") = PaneInfo(
    id = "01JNODE/fleet:$id",
    nodeId = NODE.id,
    agentStatus = "working",
    title = id,
    fleet = FleetInfo(cohort = id, command = "make test", grant = grant, label = label, state = state),
)

private val HERD = Herd(
    nodes = listOf(NODE),
    panes = listOf(
        run("KAMPR1", GRANT, "~/dev/kampr"),
        run("KAMPR2", GRANT, "~/dev/kampr", state = "exited"),
        run("KAMPR3", GRANT, "~/dev/kampr", state = "waiting"),
        run("MUFFIT", GRANT, "~/dev/muffit"),
        run("OLDER", GRANT),
        run("PERSON", null),
        PaneInfo(id = "01JNODE/w1:p1", nodeId = NODE.id, agent = "claude", agentStatus = "idle", title = "desk"),
    ),
)

private val BACKGROUND = Folds().showing(NODE.id, Area.Background)
private val KAMPR = Fold.agents(GRANT, "~/dev/kampr")

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.state(said: String): String? = onNodeWithContentDescription(said, substring = true).fetchSemanticsNode().config.getOrNull(SemanticsProperties.StateDescription)

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.listed(id: String): Boolean = onAllNodes(hasText(id, substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

@OptIn(ExperimentalTestApi::class)
class HerdAgentsTest {
    @Test
    fun anAgentsRunsAreItsBackgroundSessionsAndNotTheFleetBoards() {
        val group = HERD.groups().single()
        assertEquals(listOf("01JNODE/w1:p1"), group.terminals.map { it.id })
        assertEquals(listOf("PERSON"), HERD.cohorts().map { it.id })
        assertEquals(
            listOf("$GRANT · ~/dev/kampr" to 2, "$GRANT · ~/dev/muffit" to 1, GRANT to 1),
            group.agents.map { it.name to it.running },
        )
        assertEquals(listOf("KAMPR1", "KAMPR2", "KAMPR3"), group.agents.first().runs.map { it.title })
    }

    @Test
    fun anAgentIsOneFoldedRowUntilItIsOpened() {
        val layouts: List<Pair<String, @androidx.compose.runtime.Composable (Folds, (String, Fold, Boolean) -> Unit) -> Unit>> = listOf(
            "portrait" to { folds, onFold ->
                HerdPortrait(HERD, ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), {}, null, folds = folds, onFold = onFold)
            },
            "landscape" to { folds, onFold ->
                HerdLandscape(HERD, ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), {}, null, folds = folds, onFold = onFold)
            },
            "sidebar" to { folds, onFold ->
                HerdSidebar(HERD, ConnectionStatus.Live("full"), { 0.0 }, { 12.0 }, emptyList(), null, "", "", {}, {}, folds = folds, onFold = onFold)
            },
        )
        for ((name, layout) in layouts) {
            runComposeUiTest {
                var folds by mutableStateOf(BACKGROUND)
                setContent {
                    CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                        Box(Modifier.size(900.dp, 1600.dp)) {
                            layout(folds) { node, fold, open -> folds = folds.with(node, fold, open) }
                        }
                    }
                }
                waitForIdle()
                assertEquals("collapsed", state("Agent $GRANT · ~/dev/kampr, 2 running of 3"), name)
                assertFalse(listed("KAMPR1"), "$name listed a folded agent's run")

                onNodeWithContentDescription("Agent $GRANT · ~/dev/kampr", substring = true).performClick()
                waitForIdle()
                assertTrue(folds.open(NODE.id, KAMPR), name)
                assertEquals("expanded", state("Agent $GRANT · ~/dev/kampr, 2 running of 3"), name)
                assertTrue(listed("KAMPR1") && listed("KAMPR2") && listed("KAMPR3"), "$name hid an open agent's runs")
                assertFalse(listed("MUFFIT"), "$name opened every agent at once")
            }
        }
    }

    // An ended run comes back from `history.list` with the label of the socket that started it, and
    // is listed with that agent's live runs rather than under a row of its own.
    @Test
    fun anEndedRunIsListedWithItsAgentsLiveRuns() {
        val ended = listOf(
            HistoryEntry("01JNODE/fleet:GONE", NODE.id, "GONE", "fleet", command = "make", grant = GRANT, agentLabel = "~/dev/kampr", endedUnix = 10),
            HistoryEntry("01JNODE/fleet:BARE", NODE.id, "BARE", "fleet", command = "make", grant = GRANT, endedUnix = 9),
        ).map { it.asPane() }
        val agents = HERD.copy(ended = ended).groups().single().agents
        assertEquals(
            listOf("$GRANT · ~/dev/kampr" to 4, "$GRANT · ~/dev/muffit" to 1, GRANT to 2),
            agents.map { it.name to it.runs.size },
        )
        assertEquals("01JNODE/fleet:GONE", agents.first().runs.last().id)
    }

    @Test
    fun anOpenedAgentStaysOpenAcrossALaunch() {
        val folds = Folds.decode(BACKGROUND.with(NODE.id, KAMPR, true).encode())
        assertTrue(folds.open(NODE.id, KAMPR))
        assertFalse(folds.open(NODE.id, Fold.agents(GRANT, "~/dev/muffit")))
        assertFalse(folds.open(NODE.id, Fold.agents(GRANT, null)))
    }
}
