package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import dev.kampr.conversation.DESKTOP
import dev.kampr.conversation.files.FilesHost
import dev.kampr.conversation.files.Stack
import dev.kampr.conversation.files.Stage
import dev.kampr.conversation.files.text
import dev.kampr.conversation.tokensFor
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.net.unstagedAttachmentId
import dev.kampr.shared.review.ReviewKey
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GitAnswer
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.ApplyTo
import dev.kampr.shared.wire.GitOp
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertTrue

private val KEY = ReviewKey(NODE, ROOT, "review-ui")
private val OPENED = FilesPlace.Changes(NODE, REPO.anchor, ROOT, "Unstaged:$QUESTION")

@OptIn(ExperimentalTestApi::class)
class GitScreenTest {
    private fun ComposeUiTest.press(label: String) {
        waitUntilAtLeastOneExists(hasContentDescription(label), 5_000)
        onNodeWithContentDescription(label).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.write(label: String, words: String) {
        waitUntilAtLeastOneExists(hasContentDescription(label), 5_000)
        onNodeWithContentDescription(label).performTextInput(words)
        waitForIdle()
    }

    private fun screen(desk: RecordingDesk = RecordingDesk(), node: GitNode = GitNode(), place: FilesPlace = REPO, block: ComposeUiTest.(RecordingDesk, GitNode) -> Unit) = runComposeUiTest {
        setContent { WithDesk(desk) { Stage(node, Stack(place)) } }
        block(desk, node)
    }

    @Test
    fun aFileIsStagedUnstagedAndDiscardedAndTheRepositoryReadAgain() = screen { desk, node ->
        press("Stage $QUESTION")
        press("Unstage $QUESTION")
        press("Mark crates/kampr-core/src/wire.rs resolved")
        press("Discard the changes to $QUESTION")
        assertEquals(3, desk.ran.size, "discarding asks first")
        press("Discard")
        press("Delete notes.txt")
        press("Keep the changes")
        assertEquals(
            listOf(
                GitOp.Stage(NODE, ROOT, listOf(QUESTION)),
                GitOp.Unstage(NODE, ROOT, listOf(QUESTION)),
                GitOp.Stage(NODE, ROOT, listOf("crates/kampr-core/src/wire.rs")),
                GitOp.Discard(NODE, ROOT, listOf(QUESTION)),
            ),
            desk.ran.toList(),
        )
        assertEquals(5, node.asked.count { it == repoAttachmentId(ROOT) })
    }

    @Test
    fun aNodeThatNamesNoWritesIsOfferedNone() = screen(RecordingDesk(offered = emptySet())) { _, _ ->
        waitUntilAtLeastOneExists(hasText("question.rs"), 5_000)
        for (verb in listOf("Stage", "Unstage", "Discard", "Delete", "Push", "Pull", "Open a pull", "Commit message", "On review-ui")) {
            onAllNodesWithContentDescription(verb, substring = true).fetchSemanticsNodes().let { assertEquals(0, it.size, verb) }
        }
    }

    @Test
    fun aHunkIsStagedOrDiscardedByItself() = screen(place = OPENED) { desk, _ ->
        press("Stage change 1 of $QUESTION")
        val staged = assertIs<GitOp.Apply>(desk.ran.single())
        assertEquals(ApplyTo.Index to false, staged.to to staged.reverse)
        assertContains(staged.patch, "+        // Its tail is not a prompt.")
        assertFalse("[y/n]" in staged.patch, staged.patch)
        press("Discard change 1 of $QUESTION")
        press("Discard")
        val discarded = assertIs<GitOp.Apply>(desk.ran.last())
        assertEquals(ApplyTo.Worktree to true, discarded.to to discarded.reverse)
    }

    @Test
    fun pickedLinesAreStagedByThemselves() = screen(place = OPENED) { desk, _ ->
        press("Pick line 104 of $QUESTION")
        press("Stage the picked lines")
        val patch = assertIs<GitOp.Apply>(desk.ran.single()).patch
        assertEquals(listOf("+        // Its tail is not a prompt."), patch.lines().filter { it.startsWith("+") && !it.startsWith("+++") })
        assertEquals(emptyList(), patch.lines().filter { it.startsWith("-") && !it.startsWith("---") })
    }

    @Test
    fun aDragOverTheNumbersPicksEveryLineItCrosses() {
        for (mouse in listOf(true, false)) {
            screen(place = OPENED) { _, _ ->
                val first = "Pick line 98 of $QUESTION"
                waitUntilAtLeastOneExists(hasContentDescription(first), 5_000)
                val from = onNodeWithContentDescription(first).fetchSemanticsNode().boundsInRoot
                val to = onNodeWithContentDescription("Pick line 100 of $QUESTION").fetchSemanticsNode().boundsInRoot
                val reach = Offset(0f, to.center.y - from.center.y)
                if (mouse) {
                    onNodeWithContentDescription(first).performMouseInput {
                        moveTo(center)
                        press()
                        moveBy(reach / 2f)
                        moveBy(reach / 2f)
                        release()
                    }
                } else {
                    onNodeWithContentDescription(first).performTouchInput {
                        down(center)
                        advanceEventTime(viewConfiguration.longPressTimeoutMillis + 100)
                        moveBy(reach / 2f)
                        moveBy(reach / 2f)
                        up()
                    }
                }
                waitForIdle()
                onNodeWithText("4 lines").assertExists()
            }
        }
    }

    @Test
    fun aReviewIsWrittenOnTheLinesAndSentToTheAgentInTheRepository() = screen(place = OPENED) { desk, _ ->
        press("Pick line 103 of $QUESTION")
        press("Pick line 104 of $QUESTION")
        press("Comment on the picked lines")
        write("Comment on $QUESTION:103-104", "Say why forty.")
        press("Add comment")
        onNodeWithText("Say why forty.").assertExists()
        press("Pick removed line 99 of $QUESTION")
        press("Comment on the picked lines")
        write("Comment on $QUESTION:99", "Was this wrong?")
        press("Add comment")
        press("Finish the review, 2 comments")
        write("Overall note", "Good otherwise.")
        press("Send the review to ${CLAUDE.name}")
        val (pane, message) = desk.sent.single()
        assertEquals(CLAUDE.pane, pane)
        assertEquals(
            """
            Review of review-ui, 2 comments:

            1. $QUESTION:99 (removed line)
            ```rs
                    matches!(self.shape, Shape::Secret)
            ```
            Was this wrong?

            2. $QUESTION:103-104
            ```rs
                pub fn owns_the_screen(&self, rows: usize) -> bool {
                    // Its tail is not a prompt.
            ```
            Say why forty.

            Good otherwise.
            """.trimIndent(),
            message,
        )
        assertTrue(desk.reviews.of(KEY).isEmpty)
        onNodeWithText("Review sent to ${CLAUDE.name}").assertExists()
    }

    @Test
    fun aReviewThatCannotGoIsKept() {
        val said = "Why?"
        fun ComposeUiTest.commented() {
            press("Pick line 104 of $QUESTION")
            press("Comment on the picked lines")
            write("Comment on $QUESTION:104", said)
            press("Add comment")
            press("Finish the review, 1 comment")
        }
        screen(RecordingDesk(connected = false), place = OPENED) { desk, _ ->
            commented()
            press("Send the review to ${CLAUDE.name}")
            onNodeWithText("The review is kept.", substring = true).assertExists()
            assertEquals(said, desk.reviews.of(KEY).comments.single().said)
        }
        screen(RecordingDesk(agents = listOf(CLAUDE.copy(asking = true), CODEX)), place = OPENED) { desk, _ ->
            commented()
            onNodeWithContentDescription("Send the review to ${CLAUDE.name}").assertIsNotEnabled()
            press("${CODEX.name}, codex")
            press("Send the review to ${CODEX.name}")
            assertEquals(CODEX.pane, desk.sent.single().first)
        }
    }

    @Test
    fun aCommentOnLinesThatHaveChangedSaysSo() = screen(place = OPENED) { desk, node ->
        press("Pick line 104 of $QUESTION")
        press("Comment on the picked lines")
        write("Comment on $QUESTION:104", "Why?")
        press("Add comment")
        node.answers[unstagedAttachmentId("$ROOT/$QUESTION")] = text(EDITED.replace("Its tail is not a prompt.", "Its tail is no prompt."))
        press("Read the repository again")
        press("Finish the review, 1 comment")
        waitUntilAtLeastOneExists(hasText("These lines have changed since"), 5_000)
        assertEquals(1, desk.reviews.of(KEY).comments.size)
    }

    @Test
    fun aCommitTakesTheMessageAndARefusalSaysWhatToDo() {
        screen { desk, _ ->
            write("Commit message", "One thing")
            press("Commit 2 files")
            assertEquals(GitOp.Commit(NODE, ROOT, "One thing"), desk.ran.single())
            onNodeWithText("Committed as c0ffee1").assertExists()
            press("Amend the last commit, The question a shell never asked")
            waitUntilAtLeastOneExists(hasText("Because du is not a dialog.", substring = true), 5_000)
            press("Amend")
            assertEquals(GitOp.Commit(NODE, ROOT, "The question a shell never asked\n\nBecause du is not a dialog.", amend = true), desk.ran.last())
        }
        screen(RecordingDesk { GitAnswer(ok = false, code = "git_hook", message = "fmt: 2 files would change") }) { _, _ ->
            write("Commit message", "One thing")
            press("Commit 2 files")
            onNodeWithText("Committing was refused").assertExists()
            onNodeWithText("fmt: 2 files would change").assertExists()
            onNodeWithText("One thing").assertExists()
        }
    }

    @Test
    fun theBranchIsSwitchedMadePulledPushedAndOpenedAsAPullRequest() = screen(RecordingDesk { GitAnswer(ok = true, url = "https://x.test/7") }) { desk, _ ->
        press("On review-ui, switch branch")
        press("Switch to main")
        press("On review-ui, switch branch")
        write("Branch name", "fresh")
        press("Create fresh from here")
        press("Pull 1 commit")
        press("Push 2 commits")
        onNodeWithContentDescription("Fetch").performScrollTo()
        press("Fetch")
        onNodeWithContentDescription("Open a pull request for review-ui").performScrollTo()
        press("Open a pull request for review-ui")
        write("Description", "Why")
        press("Open the pull request")
        assertEquals(
            listOf(
                GitOp.Switch(NODE, ROOT, "main"),
                GitOp.Switch(NODE, ROOT, "fresh", create = true),
                GitOp.Pull(NODE, ROOT),
                GitOp.Push(NODE, ROOT),
                GitOp.Fetch(NODE, ROOT),
                GitOp.OpenPr(NODE, ROOT, "The question a shell never asked", "Why"),
            ),
            desk.ran.toList(),
        )
        onNodeWithContentDescription("Open the pull request in the browser").assertExists()
    }

    @Test
    fun theLinesBetweenHunksOpenAndAViewedFileIsPutAway() = screen(place = OPENED) { desk, _ ->
        press("Open lines above change 1 of $QUESTION, 97 hidden")
        waitUntilAtLeastOneExists(hasText("// line 97"), 5_000)
        onNodeWithContentDescription("Open lines above change 1 of $QUESTION, 77 hidden").assertExists()
        onAllNodesWithContentDescription("Mark $QUESTION as viewed")[0].performClick()
        waitForIdle()
        onAllNodesWithText("// line 97").fetchSemanticsNodes().let { assertEquals(0, it.size) }
        assertTrue(desk.viewed.has(NODE, ROOT, "Unstaged:$QUESTION", EDITED.substring(EDITED.indexOf("@@")).trimEnd()))
    }

    @Test
    fun withWhitespaceLeftOutNothingIsStagedInPart() = screen(place = OPENED) { _, node ->
        node.answers[unstagedAttachmentId("$ROOT/$QUESTION", ignoreSpace = true)] = text(EDITED.replace("matches!", "match!"))
        press("Ignore whitespace")
        waitUntilAtLeastOneExists(hasText("match!", substring = true), 5_000)
        onAllNodesWithContentDescription("Stage change", substring = true).fetchSemanticsNodes().let { assertEquals(0, it.size) }
        onNodeWithContentDescription("Pick line 104 of $QUESTION").assertExists()
    }

    @Test
    fun aNodeThatCannotLeaveWhitespaceOutSaysSoAndShowsTheChangeAsItIs() = screen(place = OPENED) { _, _ ->
        press("Ignore whitespace")
        waitUntilAtLeastOneExists(hasText("Whitespace is shown here", substring = true), 5_000)
        onNodeWithContentDescription("Stage change 1 of $QUESTION").assertExists()
    }

    @Test
    fun aReadThatFailsLeavesWhatIsHalfWritten() = screen { _, node ->
        write("Commit message", "Half a thought")
        node.answers.remove(repoAttachmentId(ROOT))
        press("Read the repository again")
        waitUntilAtLeastOneExists(hasText("Not found, not readable", substring = true), 5_000)
        onNodeWithText("Half a thought").assertExists()
    }

    @Test
    fun aDeskShowsTheFilesBesideTheirDiffs() = runComposeUiTest {
        val nav = Stack(REPO)
        setContent {
            WithDesk(RecordingDesk()) {
                CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk), LocalPaneIo provides GitNode()) {
                    Box(Modifier.size(DESKTOP.first, DESKTOP.second)) { FilesHost(REPO, nav) }
                }
            }
        }
        press("Changes to notes.txt, untracked, untracked")
        waitUntilAtLeastOneExists(hasText("Second."), 5_000)
        assertEquals(1, nav.places.size)
        onNodeWithContentDescription("Commit message").assertExists()
    }
}
