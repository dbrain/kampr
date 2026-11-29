package dev.kampr.conversation

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.LIVE_TURN_ID
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.LiveTurn
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import kotlin.test.Test
import kotlin.test.assertEquals

class LiveEdgeTest {
    // A muffit pane is sent the message being written both as the transcript's live turn and as
    // `convo.live`. Drawn twice under one key, the list throws and takes the app with it.
    @OptIn(ExperimentalTestApi::class)
    @Test
    fun aMessageSentAsBothATurnAndALiveEdgeIsDrawnOnce() = runComposeUiTest {
        seamView(
            PORTRAIT,
            seamPane(
                ServerMsg.ConvoTurn(PANE_ID, listOf(Turn(LIVE_TURN_ID, "assistant", null, listOf(Block.Md("half a reply"))))),
                ServerMsg.ConvoLive(PANE_ID, LiveTurn("half a reply")),
            ),
        )
        assertEquals(1, onAllNodesWithText("half a reply", useUnmergedTree = true).fetchSemanticsNodes().size)
    }
}
