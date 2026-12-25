package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.AwayBook
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.TriageItem
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.Asks
import dev.kampr.shared.ui.AwayActions
import dev.kampr.shared.ui.AwayScreen
import dev.kampr.shared.ui.HerdLandscape
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.NO_ASKS
import dev.kampr.shared.ui.News
import dev.kampr.shared.ui.newsOf
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private fun pane(name: String, status: String, minute: Int) = PaneInfo(id = "n/$name", nodeId = "n", label = name, agent = "claude", agentStatus = status, updatedAt = "2025-12-23T11:$minute:00Z")

private val ASKING = pane("tides", "blocked", 20)
private val DONE = pane("harbour", "done", 40)
private val HERD = Herd(nodes = listOf(NodeInfo("n", "desk", kind = "local", online = true)), panes = listOf(ASKING, DONE, pane("loft", "idle", 50)), known = true)
private val QUESTION = TriageItem(ASKING, "Overwrite level-3.json?", "q1")
private val LIVE = ConnectionStatus.Live("full")

@OptIn(ExperimentalTestApi::class)
class NewsSlotTest {
    @Test
    fun theNewestChangeIsSaidAndTheRestAreCounted() {
        assertEquals(News("harbour · claude finished", AgentStatus.Done, 1, 1), newsOf(HERD, listOf(QUESTION), NO_ASKS))
        assertEquals(News("harbour · claude finished", AgentStatus.Done, 0), newsOf(HERD, emptyList(), NO_ASKS), "a question put away is not news")
        assertNull(newsOf(HERD.copy(panes = emptyList()), emptyList(), NO_ASKS))
    }

    private fun ComposeUiTest.list(layout: String, news: News?, onNews: () -> Unit) = setContent {
        CompositionLocalProvider(LocalTokens provides phoneTokens()) {
            Box(Modifier.size(if (layout == "landscape") 800.dp else 400.dp, 700.dp)) {
                when (layout) {
                    "portrait" -> HerdPortrait(HERD, LIVE, { 0.0 }, { null }, {}, news = news, onNews = onNews)
                    "landscape" -> HerdLandscape(HERD, LIVE, { 0.0 }, { null }, {}, news = news, onNews = onNews)
                    else -> HerdSidebar(HERD, LIVE, { 0.0 }, { null }, null, "d", "d", {}, {}, collapsed = layout == "rail", news = news, onNews = onNews)
                }
            }
        }
    }

    @Test
    fun theSlotStandsInOnePlaceWithNewsAndWithoutAndOpensWhatHappened() {
        for (layout in listOf("portrait", "landscape", "sidebar", "rail")) {
            val places = listOf(null, News("harbour finished", AgentStatus.Done, 3, 2)).map { news ->
                var opened = 0
                var at: Any? = null
                runComposeUiTest {
                    list(layout, news) { opened++ }
                    val slot = onNodeWithContentDescription("What happened", substring = true)
                    at = slot.getUnclippedBoundsInRoot()
                    slot.performClick()
                    waitForIdle()
                }
                assertEquals(1, opened, layout)
                at
            }
            assertEquals(places[0], places[1], layout)
        }
    }

    @Test
    fun theQuestionsAndApprovalsLeadThePageWithTheirAnswers() = runComposeUiTest {
        val pressed = mutableListOf<String>()
        val asks = Asks(listOf(Approval(id = "a1", grant = "Claude", node = "n", action = "start", summary = "docker compose up -d", at = 0)), HERD.nodes) { id, decision -> pressed += "$id $decision" }
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.size(400.dp, 800.dp)) {
                    AwayScreen(
                        AwayBook(MemoryPrefs(), { HERD }) {},
                        HERD,
                        listOf(QUESTION),
                        asks,
                        0.0,
                        AwayActions({ pressed += "close" }, { pressed += "open $it" }, { pressed += "dismiss ${it.questionId}" }, { pressed += "approve ${it.questionId}" }, null, null),
                    )
                }
            }
        }
        for (label in listOf("Open tides", "Approve, and answer tides", "Dismiss tides", "Allow", "Close what happened")) {
            onNodeWithContentDescription(label, substring = true).performClick()
        }
        assertEquals(listOf("open n/tides", "approve q1", "dismiss q1", "a1 ${Decision.Allow}", "close"), pressed)
    }

    @Test
    fun aQuestionOnlyATerminalCanAnswerOffersNoApproval() = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                AwayScreen(AwayBook(MemoryPrefs(), { HERD }) {}, HERD, listOf(QUESTION.copy(approvable = false)), NO_ASKS, 0.0, AwayActions({}, {}, {}, {}, null, null))
            }
        }
        assertEquals(0, onAllNodesWithContentDescription("Approve", substring = true).fetchSemanticsNodes().size)
    }
}
