package dev.kampr.conversation.git

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import dev.kampr.conversation.files.Stack
import dev.kampr.conversation.files.Stage
import dev.kampr.conversation.files.text
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.ui.DiffSpot
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GitAnswer
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFalse

private const val CHECK = "test / unit"

@OptIn(ExperimentalTestApi::class)
class PullScreenTest {
    private val opened = mutableListOf<String>()
    private val browser = object : UriHandler {
        override fun openUri(uri: String) {
            opened += uri
        }
    }

    private fun screen(desk: RecordingDesk = RecordingDesk(hub = "H"), nav: Stack = Stack(PULL_PLACE), node: GitNode = GitNode(), block: ComposeUiTest.(RecordingDesk) -> Unit) = runComposeUiTest {
        node.answers[repoAttachmentId(ROOT)] = text(summary(more = BRANCHED))
        setContent { CompositionLocalProvider(LocalUriHandler provides browser) { WithDesk(desk) { Stage(node, nav) } } }
        block(desk)
    }

    private fun ComposeUiTest.press(label: String) {
        waitUntilAtLeastOneExists(hasContentDescription(label), 5_000)
        onNodeWithContentDescription(label).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.scrollTo(label: String) {
        waitUntilAtLeastOneExists(hasContentDescription(label), 5_000)
        onNodeWithContentDescription(label).performScrollTo()
    }

    private fun ComposeUiTest.find(label: String) {
        onNode(hasScrollToNodeAction()).performScrollToNode(hasContentDescription(label))
    }

    private fun ComposeUiTest.pressDown(label: String) {
        find(label)
        press(label)
    }

    private fun ComposeUiTest.count(label: String) = onAllNodesWithContentDescription(label, substring = true).fetchSemanticsNodes().size

    @Test
    fun itStandsOverTheChangesAndOpens() {
        val nav = Stack(REPO)
        screen(nav = nav) {
            press("Pull request #228, ${PULL.title}, 1 check failing, 1 check running, changes requested, 4 unresolved threads")
            assertEquals<Any>(PULL_PLACE, nav.places.last())
        }
    }

    @Test
    fun openingItOnGitHubIsOnePressFromTheChangesAndFromThePageAndFromEachThing() {
        screen(nav = Stack(REPO)) {
            scrollTo("Open pull request 228 in the browser, open")
            press("Open pull request 228 in the browser, open")
            assertEquals(0, count("Open a pull request for"))
        }
        screen {
            press("Open the pull request on GitHub")
            pressDown("Open src/fold.rs:41-42 on GitHub")
        }
        assertEquals(listOf(PULL_URL, PULL_URL, "$PULL_URL#T1"), opened)
        opened.clear()
        screen(RecordingDesk(hub = "H", pull = PULL.copy(url = "http://github.test/1", failing = PULL.failing.map { it.copy(url = "javascript:alert(1)") }))) {
            waitUntilAtLeastOneExists(hasText(PULL.title), 5_000)
            assertEquals(0, count("Open the pull request on GitHub") + count("Open $CHECK on GitHub"))
        }
        screen(RecordingDesk(hub = "H", pull = PULL.copy(url = "http://github.test/1")), Stack(REPO)) {
            waitUntilAtLeastOneExists(hasText(PULL.title, substring = true), 5_000)
            assertEquals(0, count("in the browser"))
        }
    }

    @Test
    fun whatWasSaidIsThereAndWhatIsSettledIsFolded() = screen {
        waitUntilAtLeastOneExists(hasText("3 failed"), 5_000)
        for (said in listOf("#228 · open · SKKapalavai", "src/fold.rs:42", "Three was a guess. I will name it.", "copilot-pull-request-reviewer · bot", "Nearly there.", "3 threads more on GitHub")) {
            onNode(hasScrollToNodeAction()).performScrollToNode(hasText(said, substring = true))
        }
        assertEquals(0, count("src/more.rs:2"))
        pressDown("Resolved, 1")
        onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Settled long ago."))
    }

    @Test
    fun whatIsPickedIsReadWholeAndGoesToTheAgentOnTheBranch() = screen { desk ->
        press("Leave out src/fold.rs:41")
        pressDown("Leave out src/elsewhere.rs:9")
        pressDown("Pick sam asked for changes")
        press("Send 3 things to ${CLAUDE.name}")
        onNodeWithContentDescription("What you add").performTextInput("Name it FOLD.")
        val whole = """
            From pull request #228 ($PULL_URL), 3 things:

            1. src/fold.rs:41-42, sam wrote:
            > Why four here, when the line above says three? The old code folded at two and the test for it still says so.

            mo answered:
            > Three was a guess. I will name it.

            2. sam asked for changes:
            > Nearly there. The fold needs a name, and the test wants to say why.

            3. The check "test / unit" failed: https://github.com/megaport/klaxon/actions/runs/1
            > 3 failed
            > src/fold.rs:42: assertion `left == right` failed
            >   left: 3
            >  right: 2

            Name it FOLD.
        """.trimIndent()
        onNodeWithText(whole).assertExists("the whole of it is there to be read")
        assertEquals(emptyList(), desk.sent)
        press("Send this to ${CLAUDE.name}")
        assertEquals(CLAUDE.pane to whole, desk.sent.single())
        onNodeWithText("Sent to ${CLAUDE.name}").assertExists()
        onNodeWithText("Nothing picked").assertExists()
        assertEquals("", desk.picks.of(PULL_URL).note)
    }

    @Test
    fun whatArrivesWhileTheMessageIsReadIsNotInIt() = screen { desk ->
        press("Send 4 things to ${CLAUDE.name}")
        desk.pull = PULL.copy(threads = PULL.threads.take(1).map { it.copy(id = "T9", said = listOf(it.said.first().copy(text = "Delete everything."))) } + PULL.threads)
        desk.pulls.ask(PULL_PLACE.of)
        waitForIdle()
        press("Send this to ${CLAUDE.name}")
        assertFalse("Delete everything." in desk.sent.single().second)
        assertContains(desk.sent.single().second, "4 things:")
        press("Send 1 thing to ${CLAUDE.name}")
    }

    @Test
    fun whatCannotGoIsKeptAndSoItIsWhenTheScreenIsLeft() {
        val desk = RecordingDesk(hub = "H", connected = false)
        screen(desk) {
            press("Leave out src/fold.rs:41")
            press("Send 3 things to ${CLAUDE.name}")
            onNodeWithContentDescription("What you add").performTextInput("Mind the test.")
            press("Send this to ${CLAUDE.name}")
            onNodeWithText("What you picked is kept.", substring = true).assertExists()
        }
        screen(desk) {
            press("Send 3 things to ${CLAUDE.name}")
            onNodeWithText("Mind the test.").assertExists()
        }
        screen(RecordingDesk(hub = "H", agents = listOf(CLAUDE.copy(asking = true), CODEX))) { asking ->
            press("Send 4 things to ${CLAUDE.name}")
            onNodeWithContentDescription("Send this to ${CLAUDE.name}").assertIsNotEnabled()
            press("${CODEX.name}, codex")
            press("Send this to ${CODEX.name}")
            assertEquals(CODEX.pane, asking.sent.single().first)
        }
    }

    @Test
    fun aThreadLeadsToItsLinesWhereTheyAreInTheDiff() {
        val nav = Stack(PULL_PLACE)
        screen(nav = nav) {
            waitUntilAtLeastOneExists(hasContentDescription("Go to src/fold.rs:41-42 in the changes"), 5_000)
            assertEquals(0, count("Go to src/elsewhere.rs:9"), "the branch does not touch it")
            press("Go to src/fold.rs:41-42 in the changes")
            assertEquals<Any>(FilesPlace.Branch(NODE, REPO.anchor, ROOT, "main", DiffSpot("src/fold.rs", ReviewSide.New, 41, 42)), nav.places.last())
            waitUntilAtLeastOneExists(hasText("2 lines"), 5_000)
            press("Comment on the picked lines")
            onNodeWithContentDescription("Comment on src/fold.rs:41-42").assertExists()
        }
        val old = Stack(PULL_PLACE)
        screen(nav = old) {
            waitUntilAtLeastOneExists(hasContentDescription("Go to src/fold.rs:41 in the changes"), 5_000)
            press("Go to src/fold.rs:41 in the changes")
            waitUntilAtLeastOneExists(hasText("1 line"), 5_000)
            press("Comment on the picked lines")
            onNodeWithText("Line 41, removed").assertExists()
        }
        screen(nav = Stack(PULL_PLACE.copy(base = null))) {
            waitUntilAtLeastOneExists(hasText("3 failed"), 5_000)
            waitForIdle()
            assertEquals(0, count("Go to "), "with no base there is no diff of the branch")
        }
    }

    @Test
    fun whoeverCannotSayIsQuiet() {
        val why = "No machine in this herd may read megaport: it needs SSO"
        screen(RecordingDesk(hub = "H", refusal = why), Stack(REPO)) {
            waitUntilAtLeastOneExists(hasText(why), 5_000)
            onNodeWithContentDescription("Open a pull request for review-ui").assertExists()
        }
        screen(RecordingDesk(hub = "H", refusal = why)) { waitUntilAtLeastOneExists(hasText(why), 5_000) }
        screen(RecordingDesk(hub = "H", pull = null)) { waitUntilAtLeastOneExists(hasText("review-ui has no pull request."), 5_000) }
        for (desk in listOf(RecordingDesk(hub = null), RecordingDesk(hub = "H", pull = null))) {
            screen(desk, Stack(REPO)) {
                waitUntilAtLeastOneExists(hasText("question.rs"), 5_000)
                assertEquals(0, onAllNodes(hasText("Pull request", substring = true)).fetchSemanticsNodes().size)
            }
        }
    }

    @Test
    fun aReadOnlyDeviceReadsAndPicksNothing() = screen(node = GitNode(readOnly = true)) {
        waitUntilAtLeastOneExists(hasText("3 failed"), 5_000)
        assertEquals(0, count("Leave out") + count("Pick ") + count("Send "))
    }

    @Test
    fun readingItAgainAsksGitHubAgain() {
        screen(nav = Stack(REPO)) { desk ->
            waitUntil(timeoutMillis = 5_000) { desk.pullAsks.isNotEmpty() }
            press("Read the repository again")
            assertEquals(listOf(false, true), desk.pullAsks.map { it.fresh })
        }
        screen { desk ->
            waitUntil(timeoutMillis = 5_000) { desk.pullAsks.isNotEmpty() }
            waitForIdle()
            press("Ask GitHub again")
            assertEquals(listOf(false, true), desk.pullAsks.map { it.fresh })
        }
        screen(RecordingDesk(hub = "H", pull = null) { GitAnswer(ok = true, url = "$PULL_URL") }, Stack(REPO)) { desk ->
            scrollTo("Open a pull request for review-ui")
            press("Open a pull request for review-ui")
            press("Open the pull request")
            waitUntil(timeoutMillis = 5_000) { desk.pullAsks.last().fresh }
        }
    }
}
