package dev.kampr.shared

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.ListView
import dev.kampr.shared.theme.KamprTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.HerdListing
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.SidePulls
import dev.kampr.shared.ui.sessionsOf
import dev.kampr.shared.wire.Pulls
import kotlin.test.Test
import kotlin.test.assertEquals

@OptIn(ExperimentalTestApi::class)
class SidePullsTest {
    private val went = mutableListOf<String>()

    private fun sidebar(pulls: Pulls?, act: ComposeUiTest.() -> Unit) = runComposeUiTest {
        var view by mutableStateOf(ListView.Sessions)
        val side = pulls?.let { SidePulls(it, CHECKED_OUT::sessionsOf) { went += "page" } }
        setContent {
            KamprTheme(themeOf("soft"), TypeScale.Desk) {
                HerdSidebar(CHECKED_OUT, ConnectionStatus.Live("full"), { (PULLS.at + 200) * 1000.0 }, { 4.0 }, null, "desk", "full access", { went += it }, {}, listing = HerdListing(view, onView = { view = it }, pulls = side))
            }
        }
        act()
    }

    private fun ComposeUiTest.count(said: String) = onAllNodes(hasContentDescription(said, substring = true)).fetchSemanticsNodes().size

    private fun ComposeUiTest.tap(said: String) {
        onNode(hasContentDescription(said, substring = true)).performClick()
        waitForIdle()
    }

    @Test
    fun aPullRequestLeadsToItsSessionOrElseToThePage() {
        val first = PULLS.prs.first().copy(panes = listOf("S/n:4"))
        sidebar(PULLS.copy(prs = listOf(first) + PULLS.prs.drop(1))) {
            tap("List pull requests, ${PULLS.prs.count { it.loud }} waiting on you")
            tap("opens the session ospf traps")
            tap("dbrain/kampr#24")
            tap("Your teams · 120")
        }
        assertEquals(listOf("S/n:4", "page", "page"), went)
    }

    @Test
    fun aQuietListSaysSoAndOneNobodyCanReadIsNotOffered() {
        sidebar(PULLS.copy(prs = emptyList(), more = emptyMap())) {
            tap("List pull requests")
            assertEquals(0, count("waiting on you"))
            assertEquals(1, count("All pull requests"))
        }
        sidebar(null) { assertEquals(0, count("List pull requests")) }
    }
}
