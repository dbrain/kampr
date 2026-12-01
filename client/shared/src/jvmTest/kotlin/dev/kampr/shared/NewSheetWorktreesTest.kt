package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.NewSheet
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PROVIDER_HERDR
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Worktree
import kotlin.test.Test
import kotlin.test.assertEquals

private val NODE = NodeInfo(
    id = "01JNODE",
    name = "comingclean",
    kind = "local",
    online = true,
    reachable = true,
    native = true,
    herdr = true,
    ops = listOf("worktree.list", "worktree.remove"),
)
private val FROM = PaneInfo(id = "01JNODE/n:01ja", nodeId = "01JNODE", provider = "native", cwd = "/srv/api")
private val TREES = listOf(
    Worktree("/srv/api", "main", main = true),
    Worktree("/srv/api-feat-x", "feat/x"),
    Worktree("/srv/api-feat-y", "feat/y", open = "01JNODE/n:01jy"),
)
private const val COUNTS = "2 changed files"

private class WorktreeSheet(val node: NodeInfo = NODE) {
    val outcome = mutableStateOf<ServerMsg.Managed?>(null)
    val sent = mutableListOf<ManageOp>()
    val rids = mutableListOf<String>()
    val created = mutableListOf<String>()

    fun answer(ok: Boolean = true, code: String? = null, message: String? = null, worktrees: List<Worktree>? = null) {
        outcome.value = ServerMsg.Managed(
            op = sent.last().op,
            ok = ok,
            id = null,
            rid = rids.last(),
            code = code,
            message = message,
            worktrees = worktrees,
        )
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.existing(sheet: WorktreeSheet, form: String = "Kampr worktree,") {
    setContent {
        CompositionLocalProvider(LocalTokens provides phoneTokens()) {
            Box(Modifier.size(420.dp, 2400.dp)) {
                NewSheet(
                    breakpoint = Breakpoint.Portrait,
                    node = sheet.node,
                    pane = FROM,
                    nodes = listOf(sheet.node),
                    caps = null,
                    outcome = sheet.outcome.value,
                    onManage = { sheet.sent += it },
                    onNode = {},
                    onNodePicker = {},
                    onDismiss = {},
                    onCreated = { sheet.created += it },
                    onAsk = { op, rid ->
                        sheet.sent += op
                        sheet.rids += rid
                    },
                )
            }
        }
    }
    waitForIdle()
    if (form.startsWith("Worktree")) press("Herdr options")
    press(form)
    onNodeWithText("Existing path").performClick()
    settle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.settle() {
    mainClock.advanceTimeBy(1_000)
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.stepBack() {
    press("Back")
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.press(description: String) {
    onNodeWithContentDescription(description, substring = true).performSemanticsAction(SemanticsActions.OnClick)
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
class NewSheetWorktreesTest {
    @Test
    fun theRepositorysWorktreesAreListedAndATapOpensOne() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        assertEquals(listOf<ManageOp>(ManageOp.WorktreeList(NODE.id, "/srv/api")), sheet.sent)
        sheet.answer(worktrees = TREES)
        waitForIdle()
        press("Open worktree feat/x")
        assertEquals(ManageOp.WorktreeOpen(NODE.id, "/srv/api-feat-x", "/srv/api"), sheet.sent.last())
    }

    @Test
    fun aWorktreeAlreadyOpenIsGoneToRatherThanOpenedAgain() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.answer(worktrees = TREES)
        waitForIdle()
        press("Open worktree feat/y")
        assertEquals(listOf("01JNODE/n:01jy"), sheet.created)
        assertEquals(1, sheet.sent.size, "${sheet.sent}")
    }

    @Test
    fun removingAsksOnceAndAgainForWhatItWouldLose() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.answer(worktrees = TREES)
        waitForIdle()
        onNodeWithContentDescription("Remove worktree main").assertDoesNotExist()
        press("Remove worktree feat/x")
        assertEquals(1, sheet.sent.size, "removed without asking: ${sheet.sent}")
        onNodeWithText("Remove worktree").performClick()
        waitForIdle()
        assertEquals(ManageOp.WorktreeRemove(NODE.id, "/srv/api-feat-x", cwd = "/srv/api"), sheet.sent.last())

        sheet.answer(ok = false, code = "worktree_dirty", message = COUNTS)
        waitForIdle()
        assertEquals(2, sheet.sent.size, "forced without asking: ${sheet.sent}")
        onNodeWithText(COUNTS).assertExists()
        onNodeWithText("Remove and lose changes").performClick()
        waitForIdle()
        assertEquals(ManageOp.WorktreeRemove(NODE.id, "/srv/api-feat-x", force = true, cwd = "/srv/api"), sheet.sent.last())

        sheet.answer()
        settle()
        assertEquals(ManageOp.WorktreeList(NODE.id, "/srv/api"), sheet.sent.last(), "what is left was not asked for")
        onNodeWithText("Existing path").assertExists()
    }

    @Test
    fun theConfirmationNamesWhatOnlyThatWorktreeHas() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.answer(worktrees = TREES + Worktree("/srv/api-loose", commits = 2, ignored = ".env, target/"))
        waitForIdle()
        onNodeWithText("2 commits on no branch", substring = true).assertExists()
        press("Remove worktree api-loose")
        onNodeWithText("Deletes /srv/api-loose. Also deletes ignored files: .env, target/.").assertExists()
        stepBack()
        press("Remove worktree feat/x")
        onNodeWithText("Deletes /srv/api-feat-x. The branch stays.").assertExists()
    }

    @Test
    fun aWorktreeWhoseDirectoryIsGoneIsNotOpenedAndIsTakenOffTheList() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.answer(worktrees = TREES + Worktree("/srv/api-gone", "feat/gone", gone = true))
        waitForIdle()
        onNodeWithText("directory already gone", substring = true).assertExists()
        onNodeWithContentDescription("Open worktree feat/gone").assertDoesNotExist()
        press("Remove worktree feat/gone")
        onNodeWithText("The directory /srv/api-gone is already gone; this takes git's record of it away. The branch stays.").assertExists()
        onNodeWithText("Remove worktree").performClick()
        waitForIdle()
        assertEquals(ManageOp.WorktreeRemove(NODE.id, "/srv/api-gone", cwd = "/srv/api"), sheet.sent.last())
    }

    @Test
    fun aRemovalIsShownUnderWayAndIsNotSentTwice() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.answer(worktrees = TREES)
        waitForIdle()
        press("Remove worktree feat/x")
        onNodeWithText("Remove worktree").performClick()
        waitForIdle()
        onNodeWithText("Removing…").assertIsNotEnabled()
        mainClock.advanceTimeBy(100_000)
        waitForIdle()
        onNodeWithText("Removing…").assertIsNotEnabled()
        assertEquals(2, sheet.sent.size, "${sheet.sent}")

        stepBack()
        onNodeWithText("Removing feat/x…", substring = true).assertExists()
        press("Remove worktree feat/y")
        onNodeWithText("Removing…").assertIsNotEnabled()
        stepBack()
        sheet.answer(ok = false, code = "worktree_dirty", message = COUNTS)
        settle()
        onNodeWithText(COUNTS).assertExists()
        sheet.answer(worktrees = TREES)
        waitForIdle()
        press("Remove worktree feat/y")
        onNodeWithText("Remove worktree").assertExists()
    }

    @Test
    fun aRefusedRemovalGoesBackToTheListAndSaysWhy() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.answer(worktrees = TREES)
        waitForIdle()
        press("Remove worktree feat/x")
        onNodeWithText("Remove worktree").performClick()
        waitForIdle()
        sheet.answer(ok = false, code = "bad_request", message = "a session is running there")
        settle()
        onNodeWithText("a session is running there").assertExists()
        onNodeWithText("Existing path").assertExists()
    }

    @Test
    fun anAnswerToAnOlderAskIsNotShown() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet)
        sheet.outcome.value = ServerMsg.Managed(op = "worktree.list", ok = true, id = null, rid = "worktrees-0", worktrees = TREES)
        waitForIdle()
        onNodeWithContentDescription("Open worktree feat/x").assertDoesNotExist()
    }

    @Test
    fun herdrsFormAsksForHerdrsWorktrees() = runComposeUiTest {
        val sheet = WorktreeSheet()
        existing(sheet, "Worktree,")
        assertEquals(listOf<ManageOp>(ManageOp.WorktreeList(NODE.id, "/srv/api", PROVIDER_HERDR)), sheet.sent)
    }

    @Test
    fun anOlderNodeIsAskedNothingAndAPathCanStillBeTyped() = runComposeUiTest {
        val sheet = WorktreeSheet(NODE.copy(ops = emptyList()))
        existing(sheet)
        assertEquals(emptyList(), sheet.sent)
        onNodeWithContentDescription("Path").performTextInput("/srv/elsewhere")
        press("Open worktree")
        assertEquals(ManageOp.WorktreeOpen(NODE.id, "/srv/elsewhere", "/srv/api"), sheet.sent.last())
    }
}
