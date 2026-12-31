package dev.kampr.conversation

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.BlockCut
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals

private const val PATCH = "@@ -1 +1 @@\n-was\n+became\n"

private fun asks() = RecordingIo.sent.filterIsInstance<ClientMsg.ConvoWhole>()

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.count(text: String) = onAllNodesWithText(text, substring = true, useUnmergedTree = true).fetchSemanticsNodes().size

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.tell(store: KamprStore, frame: ServerMsg) {
    runOnIdle { store.accept(frame) }
    waitForIdle()
}

// By its action: the middle of the row is the file's own link.
@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.open() {
    onNodeWithContentDescription("Show what was sent to Edit", substring = true).performSemanticsAction(SemanticsActions.OnClick)
    waitForIdle()
}

private fun edit(patch: String, cut: BlockCut? = null) = Turn(
    "m9",
    "assistant",
    null,
    listOf(Block.Tool("Edit", "/x/l.json", 1, "done"), Block.Diff("/x/l.json", patch, cut)),
)

@OptIn(ExperimentalTestApi::class)
class WholeBlockTest {
    @BeforeTest
    fun fresh() = RecordingIo.sent.clear()

    @Test
    fun aCutEditIsFetchedAPartAtATimeAndOnlyOnceItIsOpened() = runComposeUiTest {
        val cut = BlockCut("m9", 1, PATCH.length.toLong(), added = 7, removed = 5)
        val store = seamStore(ServerMsg.ConvoTurn(PANE_ID, listOf(edit("@@ -1 +1 @@\n-w… 9 KB more\n", cut))))
        seamView(PORTRAIT, store.pane(PANE_ID))
        onNodeWithText("+7", substring = true, useUnmergedTree = true).assertExists()
        assertEquals(emptyList(), asks())

        open()
        assertEquals(listOf(ClientMsg.ConvoWhole(PANE_ID, null, "m9", 1, 0)), asks())
        assertEquals(1, count("loading"))

        tell(store, ServerMsg.ConvoPiece(PANE_ID, null, "m9", 1, 0, PATCH.take(14), 14))
        assertEquals(ClientMsg.ConvoWhole(PANE_ID, null, "m9", 1, 14), asks().last())
        tell(store, ServerMsg.ConvoPiece(PANE_ID, null, "m9", 1, 14, PATCH.drop(14), null))
        onNodeWithText("became", useUnmergedTree = true).assertExists()
        assertEquals(0, count("loading") + count("KB more"))
        assertEquals(2, asks().size)
    }

    @Test
    fun aLongMessageGoesOnWhenItIsAskedTo() = runComposeUiTest {
        val cut = BlockCut("m9", 0, 3_000, shown = 2_000)
        val said = Turn("m9", "assistant", null, listOf(Block.Md("The start of it… 1 KB more", cut = cut)))
        val store = seamStore(ServerMsg.ConvoTurn(PANE_ID, listOf(said)))
        seamView(PORTRAIT, store.pane(PANE_ID))
        assertEquals(emptyList(), asks())
        onNodeWithText("2 KB of 3 KB", useUnmergedTree = true).assertExists()
        onNodeWithContentDescription("Show more of this").performClick()
        waitForIdle()
        assertEquals(listOf(ClientMsg.ConvoWhole(PANE_ID, null, "m9", 0, 2_000)), asks())
        tell(store, ServerMsg.ConvoPiece(PANE_ID, null, "m9", 0, 2_000, " and the end", null))
        onNodeWithText("The start of it and the end", useUnmergedTree = true).assertExists()
        assertEquals(0, count(" of 3 KB"))
    }

    @Test
    fun aPatchOfManyLinesIsDrawnAsFarAsIsAskedFor() = runComposeUiTest {
        val lines = (1..450).joinToString("") { "+line $it\n" }
        val store = seamStore(ServerMsg.ConvoTurn(PANE_ID, listOf(edit("@@ -0,0 +1,450 @@\n$lines"))))
        seamView(PORTRAIT, store.pane(PANE_ID))
        open()
        assertEquals(0, count("line 450"))
        onNodeWithContentDescription("Show more of this patch", substring = true).performScrollTo().performClick()
        waitForIdle()
        assertEquals(1, count("line 450"))
    }
}
