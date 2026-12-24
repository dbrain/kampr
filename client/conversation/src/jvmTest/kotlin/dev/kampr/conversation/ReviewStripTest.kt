package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import dev.kampr.shared.net.RepoHead
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.nodeOfPane
import kotlin.test.Test
import kotlin.test.assertEquals

private const val OFFER = "Review changes, 3 files changed · 1 commit not pushed"

private class Folder(var repo: RepoHead?) : PaneIo by RecordingIo {
    var asked = 0
    override suspend fun repoOf(paneId: String, dir: String): RepoHead? {
        asked++
        return repo.takeIf { dir == "/r/src" }
    }
}

@OptIn(ExperimentalTestApi::class)
class ReviewStripTest {
    private val node = Folder(RepoHead("/r", "it", changed = 3, ahead = 1))
    private val opened = mutableListOf<FilesPlace>()
    private var info by mutableStateOf(demoInfo().copy(cwd = "/r/src", agentStatus = "idle"))

    private fun conversation(block: ComposeUiTest.() -> Unit) = runComposeUiTest {
        val pane = runPane()
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone), LocalPaneIo provides node, LocalOpenPlace provides { opened += it }) {
                Box(Modifier.size(PORTRAIT.first, PORTRAIT.second)) { ConversationView(pane, info, Modifier) }
            }
        }
        block()
    }

    @Test
    fun anAgentThatHasStoppedInARepositoryOffersItsChangesForReview() = conversation {
        waitUntilAtLeastOneExists(hasContentDescription(OFFER), 5_000)
        onNodeWithContentDescription(OFFER).performClick()
        assertEquals<FilesPlace>(FilesPlace.Repo(nodeOfPane(PANE_ID), PANE_ID, "/r"), opened.single())
        info = info.copy(agentStatus = "working")
        waitForIdle()
        assertEquals(0, onAllNodesWithContentDescription(OFFER).fetchSemanticsNodes().size, "not while it works")
    }

    @Test
    fun nothingIsOfferedWhereThereIsNothingToReview() {
        for (repo in listOf(null, RepoHead("/r", "it"))) {
            node.repo = repo
            node.asked = 0
            conversation {
                waitUntil(timeoutMillis = 5_000) { node.asked > 0 }
                waitForIdle()
                assertEquals(0, onAllNodesWithContentDescription("Review changes", substring = true).fetchSemanticsNodes().size)
            }
        }
    }
}
