package dev.kampr.conversation

import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

// Turns `from` until `until`, a question every eighth and the agent's replies between, so a page
// boundary falls inside a reply as it does in a real transcript.
private fun page(from: Int, until: Int, more: Boolean, fresh: Boolean = false): String {
    val turns = (from until until).joinToString(",") { n ->
        val role = if (n % 8 == 0) "user" else "assistant"
        """{"id":"t$n","role":"$role","blocks":[{"b":"md","text":"turn $n\n\nWORDS"}]}"""
    }.replace("WORDS", "words ".repeat(40))
    val freshly = if (fresh) """"fresh":true,""" else ""
    return """{"t":"convo","pane":"$PANE_ID","cursor":"t$from","more":$more,$freshly"turns":[$turns]}"""
}

// A page of older turns landing keeps the reader where they were. The list anchored on its first
// row, which was the "loading earlier turns" row or a reply whose key changes once its earlier
// steps arrive, so it stayed at the top, asked for the next page and did it again until there was
// no more: a small scroll up went to the very start of the session.
@OptIn(ExperimentalTestApi::class)
class PagingKeepsPlaceTest {
    @Test
    fun aPageOfOlderTurnsLeavesTheReaderWhereTheyWere() {
        runComposeUiTest {
            RecordingIo.sent.clear()
            val (store, pane) = demoPane(page(100, 140, more = true, fresh = true))
            setContent {
                CompositionLocalProvider(
                    LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
                    LocalPaneIo provides RecordingIo,
                    LocalConnectionStatus provides ConnectionStatus.Live("full"),
                ) {
                    ConversationView(pane, demoInfo(status = "idle"), Modifier.size(400.dp, 800.dp))
                }
            }
            waitForIdle()
            repeat(60) { onAllNodes(isRoot())[0].performTouchInput { swipeDown(height * 0.2f, height * 0.6f, durationMillis = 200) } }
            waitForIdle()
            val loads = { RecordingIo.sent.filterIsInstance<ClientMsg.ConvoLoad>().map { it.before } }
            assertEquals(listOf("t100"), loads(), "at the top")

            store.accept(requireNotNull(Wire.decode(page(60, 100, more = true))))
            waitForIdle()
            mainClock.advanceTimeBy(1_000)
            waitForIdle()
            assertEquals(listOf("t100"), loads(), "one page asked for the next")
            assertTrue(
                onAllNodesWithText("turn 100", substring = true).fetchSemanticsNodes().isNotEmpty(),
                "the turn the reader was on went off the screen",
            )
        }
    }
}
