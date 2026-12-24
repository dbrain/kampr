package dev.kampr.conversation.git

import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import dev.kampr.conversation.files.Stack
import dev.kampr.conversation.files.Stage
import dev.kampr.conversation.files.text
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.ui.FilesPlace
import kotlin.test.Test
import kotlin.test.assertEquals

private val COMMIT = FilesPlace.Commit(NODE, REPO.anchor, ROOT, SHA)
private val BRANCH = FilesPlace.Branch(NODE, REPO.anchor, ROOT, "main")

@OptIn(ExperimentalTestApi::class)
class CommittedReviewTest {
    private val desk = RecordingDesk()
    private val node = GitNode()

    private fun ComposeUiTest.press(label: String) {
        waitUntilAtLeastOneExists(hasContentDescription(label), 5_000)
        onNodeWithContentDescription(label).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.comment(on: String, where: String, words: String) {
        press(on)
        press("Comment on the picked lines")
        onNodeWithContentDescription("Comment on $where").performTextInput(words)
        press("Add comment")
    }

    private fun screen(nav: Stack, block: ComposeUiTest.() -> Unit) = runComposeUiTest {
        setContent { WithDesk(desk) { Stage(node, nav) } }
        block()
    }

    @Test
    fun commentsOnACommitAndOnTheBranchGoInTheOneReview() {
        node.answers[repoAttachmentId(ROOT)] = text(summary(changes = emptyList()))
        val nav = Stack(COMMIT)
        screen(nav) {
            comment("Pick line 41 of src/fold.rs", "src/fold.rs:41", "Why three?")
            assertEquals(0, onAllNodesWithContentDescription("Stage", substring = true).fetchSemanticsNodes().size)
            nav.replace(BRANCH)
            comment("Pick line 2 of src/more.rs", "src/more.rs:2", "Unused.")
            assertEquals(0, onAllNodesWithContentDescription("Edit the comment on src/fold.rs:41").fetchSemanticsNodes().size, "it was made on another diff")
            nav.replace(REPO)
            waitUntilAtLeastOneExists(hasText("8a50ea5 · Danny", substring = true).and(hasText("1 comment", substring = true)), 5_000)
            press("Finish the review, 2 comments")
            onNodeWithText("On commit 8a50ea5").assertExists()
            onNodeWithText("On everything on this branch").assertExists()
            press("Send the review to ${CLAUDE.name}")
        }
        assertEquals(
            "Review of review-ui, 2 comments:\n\n1. src/fold.rs:41\n```rs\nlet b = 3;\n```\nWhy three?\n\n2. src/more.rs:2\n```rs\nuse b;\n```\nUnused.",
            desk.sent.single().second,
        )
    }

    @Test
    fun theWholeBranchIsOfferedOnlyWhereTheSummaryNamesItsBase() {
        val label = "Everything on this branch, every commit since main"
        screen(Stack(REPO)) {
            waitUntilAtLeastOneExists(hasText("Recent commits"), 5_000)
            assertEquals(0, onAllNodesWithContentDescription(label).fetchSemanticsNodes().size)
        }
        node.answers[repoAttachmentId(ROOT)] = text(summary(changes = emptyList(), more = ""","base":"main""""))
        val nav = Stack(REPO)
        screen(nav) {
            press(label)
            assertEquals(BRANCH, nav.places.last())
            waitUntilAtLeastOneExists(hasText("2 files changed"), 5_000)
        }
    }

    @Test
    fun aCommitOpensItsHiddenLinesAndIsTickedOff() = screen(Stack(COMMIT)) {
        press("Open lines above change 1 of src/fold.rs, 39 hidden")
        waitUntilAtLeastOneExists(hasText("// fold 20"), 5_000)
        press("Mark src/fold.rs as viewed")
        assertEquals(0, onAllNodesWithContentDescription("Pick line 41 of src/fold.rs").fetchSemanticsNodes().size)
        onNodeWithText("1/1").assertExists()
    }

    @Test
    fun aCommitIsReadWithoutItsWhitespaceWhereTheNodeCan() {
        screen(Stack(COMMIT)) {
            press("Ignore whitespace")
            waitUntilAtLeastOneExists(hasText("Whitespace is shown here", substring = true), 5_000)
            onNodeWithText("let b = 3;").assertExists()
        }
        val spaceless = "commit $SHA\n\ndiff --git a/src/fold.rs b/src/fold.rs\n--- a/src/fold.rs\n+++ b/src/fold.rs\n@@ -41 +41 @@\n-let b = 2;\n+let b = 33;\n"
        node.answers[commitAttachmentId(ROOT, SHA, ignoreSpace = true)] = text(spaceless)
        screen(Stack(COMMIT)) {
            press("Ignore whitespace")
            waitUntilAtLeastOneExists(hasText("let b = 33;"), 5_000)
        }
    }

    @Test
    fun aDeviceThatMayOnlyReadWritesNoComments() = runComposeUiTest {
        setContent { WithDesk(desk) { Stage(GitNode(readOnly = true), Stack(COMMIT)) } }
        waitUntilAtLeastOneExists(hasText("let b = 3;"), 5_000)
        assertEquals(0, onAllNodesWithContentDescription("Pick line", substring = true).fetchSemanticsNodes().size)
    }
}
