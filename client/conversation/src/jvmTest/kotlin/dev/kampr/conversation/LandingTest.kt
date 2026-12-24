package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.NumberedLines
import dev.kampr.conversation.files.TextStream
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.Landing
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PAST
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import kotlin.test.Test
import kotlin.test.assertEquals

private const val AT = "2026-08-23T09:00:00.000Z"

private fun turns(page: String) = (0 until 12).flatMap { n ->
    listOf(
        Turn("u-$page-$n", "user", AT, listOf(Block.Md("$page question number $n"))),
        Turn("a-$page-$n", "assistant", AT, listOf(Block.Md("$page answer number $n"))),
    )
}

// The page before each cursor.
private val OLDER = mapOf("u-new-0" to "old", "u-old-0" to "older", "u-older-0" to "oldest")

// A node whose own search finds none of it: the words are apart in the turn that was opened.
private class LandingIo(private val store: KamprStore) : PaneIo {
    override val searchesTranscript = true
    override fun send(msg: ClientMsg) {
        when (msg) {
            is ClientMsg.ConvoFind -> store.accept(ServerMsg.ConvoFound(PANE_ID, msg.query, emptyList(), 0))

            is ClientMsg.ConvoLoad -> OLDER[msg.before]?.let { page ->
                store.accept(ServerMsg.Convo(pane = PANE_ID, cursor = "u-$page-0", more = "u-$page-0" in OLDER, turns = turns(page)))
            }

            else -> Unit
        }
    }
    override fun prefs(paneId: String): PanePrefs = PanePrefs()
    override fun show(view: PaneView) = Unit
}

@OptIn(ExperimentalTestApi::class)
class LandingTest {
    private fun ComposeUiTest.opened(store: KamprStore, still: Boolean) = setContent {
        CompositionLocalProvider(
            LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
            LocalPaneIo provides LandingIo(store),
            LocalReduceMotion provides still,
        ) {
            Box(Modifier.size(PORTRAIT.first, PORTRAIT.second)) {
                ConversationView(store.pane(PANE_ID), demoInfo().copy(provider = PAST), Modifier.fillMaxSize())
            }
        }
    }

    // Opened before the node has sent any of it, which is how a hit in a past conversation is.
    private fun landsOn(page: String, still: Boolean) = runComposeUiTest {
        val store = KamprStore()
        store.pane(PANE_ID).landing = Landing("a-$page-3", "answer $page", "$page answer number 3", "assistant")
        opened(store, still)
        waitForIdle()
        store.accept(ServerMsg.Convo(pane = PANE_ID, cursor = "u-new-0", more = true, turns = turns("new")))
        waitUntil("the page it is in", 20_000) { onAllNodesWithText("$page answer number 3", substring = true).fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()
        onAllNodesWithText("$page answer number 3").onFirst().assertIsDisplayed()
        onNodeWithContentDescription("Match 1 of 1", substring = true).assertExists()
        assertEquals(null, store.pane(PANE_ID).landing)
        onNodeWithText("A past conversation", substring = true).assertExists()
    }

    @Test
    fun aTurnFoundFromOutsideIsPagedToAndStoodOnAndNothingCanBeSent() = listOf(true, false).forEach { landsOn("old", it) }

    @Test
    fun aTurnSeveralPagesBackIsPagedTo() = listOf(true, false).forEach { landsOn("oldest", it) }

    @Test
    fun aFileOpensAtTheLineItWasFoundOn() = runComposeUiTest {
        val text = (1..900).joinToString("\n") { "line number $it" }
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone)) {
                Box(Modifier.size(400.dp, 600.dp)) { NumberedLines(TextStream.whole(text.encodeToByteArray(), "text/plain"), null, open = 640) }
            }
        }
        waitForIdle()
        onNodeWithText("line number 640").assertIsDisplayed()
    }
}
