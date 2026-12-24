package dev.kampr.conversation.files

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.git.CommitView
import dev.kampr.conversation.tokensFor
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.DiffLayout
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalDiffLayout
import dev.kampr.shared.ui.LocalPaneIo
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val PANE = "01JNODE/w3:p2"
private const val REPO = "/home/u/demo"
private val PLACE = FilesPlace.Commit("01JNODE", PANE, REPO, "8a50ea5")

private fun file(name: String, lines: Int) = "diff --git a/$name b/$name\n--- a/$name\n+++ b/$name\n@@ -7,${lines + 1} +7,${lines + 1} @@ fun $name()\n" +
    (1..lines).joinToString("") { " kept $it\n" } + "-val total = one($name)\n+val total = two($name)\n"

private val COMMIT = "commit 8a50ea5\n\n    the subject\n\n" + file("a.kt", 60) + file("b.kt", 60) + file("c.kt", 1)

@OptIn(ExperimentalTestApi::class)
class CommitViewTest {
    private val prefs = MemoryPrefs()

    private fun commit(width: Dp, block: ComposeUiTest.() -> Unit) = runComposeUiTest {
        val node = FileNode(mapOf(commitAttachmentId(REPO, "8a50ea5") to text(COMMIT)))
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk),
                LocalPaneIo provides node,
                LocalDiffLayout provides DiffLayout(prefs),
            ) {
                Box(Modifier.requiredSize(width, 700.dp)) { CommitView(PLACE, Stack(PLACE), Modifier.fillMaxSize()) }
            }
        }
        waitUntilAtLeastOneExists(hasContentDescription("Fold the patch for a.kt"), 5_000)
        block()
    }

    private fun ComposeUiTest.shows(text: String) = onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    @Test
    fun theFileListGoesToAFileFurtherDownEvenAFoldedOne() {
        for (width in listOf(420.dp, 1200.dp)) {
            commit(width) {
                assertTrue(!shows("two(b.kt)"))
                onNodeWithContentDescription("Go to c.kt, modified, 1 added, 1 removed").performClick()
                waitForIdle()
                assertTrue(shows("two(c.kt)"), "$width")
            }
        }
    }

    @Test
    fun aFoldedFileShowsOnlyItsHeader() = commit(420.dp) {
        onNodeWithContentDescription("Fold the patch for a.kt").performClick()
        waitForIdle()
        assertTrue(!shows("kept 1") || onNodeWithContentDescription("Show the patch for a.kt").fetchSemanticsNode().boundsInRoot.bottom < onNodeWithContentDescription("Fold the patch for b.kt").fetchSemanticsNode().boundsInRoot.bottom)
        assertEquals(0, onAllNodesWithText("fun a.kt()", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun twoColumnsWhereThereIsRoomUntilSomebodyPicks() {
        commit(420.dp) { onNodeWithContentDescription("Unified diff").assertIsSelected() }
        commit(1200.dp) {
            onNodeWithContentDescription("Side by side diff").assertIsSelected()
            onNodeWithContentDescription("Unified diff").performClick()
            waitForIdle()
            onNodeWithContentDescription("Unified diff").assertIsSelected()
        }
        commit(1200.dp) { onNodeWithContentDescription("Unified diff").assertIsSelected() }
    }

    @Test
    fun aRowSaysItsNumbersAndInksItsWords() = commit(420.dp) {
        onNodeWithContentDescription("Go to c.kt, modified, 1 added, 1 removed").performClick()
        waitForIdle()
        assertTrue(shows("8   -") && shows("  8 +"), "both numbers stand before the sign")
        val into = mutableListOf<TextLayoutResult>()
        val _ = onNodeWithText("val total = two(c.kt)").fetchSemanticsNode().config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(into)
        val drawn = into.single().layoutInput.text
        val spans = drawn.spanStyles
        assertTrue(spans.any { drawn.text.substring(it.start, it.end) == "two" && it.item.background.alpha > 0f }, "the word that changed")
        assertTrue(spans.any { drawn.text.substring(it.start, it.end) == "val" && it.item.color.alpha > 0f }, "the keyword")
    }
}
