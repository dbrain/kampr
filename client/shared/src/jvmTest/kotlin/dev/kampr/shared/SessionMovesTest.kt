package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.PaneActionsSheet
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NativeExit
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.SplitDirection
import dev.kampr.shared.wire.Tile
import kotlin.test.Test
import kotlin.test.assertEquals

private const val CLEAR = "Clear"
private const val OUT = "Take out of split"
private const val BESIDE = "Move beside…"
private const val LEAVE = "Leave workspace"
private val EVERY = listOf(CLEAR, OUT, BESIDE, LEAVE)
private val OPS = listOf("native.move", "native.swap", "pane.clear")

private val ALONE = PaneInfo(id = "01JNODE/n:01ja", nodeId = "01JNODE", label = "build", provider = "native", sessionId = "01ja")
private val OTHER = PaneInfo(id = "01JNODE/n:01jb", nodeId = "01JNODE", label = "logs", provider = "native", sessionId = "01jb")
private val AWAY = OTHER.copy(id = "01JPEER/n:01jc", nodeId = "01JPEER")
private val SPLIT = ALONE.copy(tile = Tile("01JNODE/kg:1"))
private val HELD = ALONE.copy(workspaceId = "01JNODE/kw:api", workspace = "api")
private val HERDRS = PaneInfo(id = "01JNODE/w1:p1", nodeId = "01JNODE", label = "zsh", tabId = "01JNODE/w1:t1", workspaceId = "01JNODE/w1")

private data class Case(val what: String, val pane: PaneInfo, val panes: List<PaneInfo>, val ops: List<String>, val rows: List<String>)

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.sheet(pane: PaneInfo, panes: List<PaneInfo>, sent: MutableList<ManageOp>) = setContent {
    CompositionLocalProvider(LocalTokens provides phoneTokens()) {
        Box(Modifier.fillMaxSize()) {
            PaneActionsSheet(Breakpoint.Portrait, pane, null, { sent += it }, {}, panes = panes, ops = OPS)
        }
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.press(text: String) {
    onNodeWithText(text).performClick()
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
class SessionMovesTest {
    @Test
    fun aRowIsOfferedOnlyWhereItHasSomethingToDoAndTheNodeTakesIt() = runComposeUiTest {
        val cases = listOf(
            Case("a node that takes none of it", SPLIT.copy(workspaceId = "01JNODE/kw:api"), listOf(OTHER), emptyList(), emptyList()),
            Case("a session on its own", ALONE, listOf(ALONE, AWAY), OPS, listOf(CLEAR)),
            Case("another session on the same machine", ALONE, listOf(ALONE, OTHER), OPS, listOf(CLEAR, BESIDE)),
            Case("a session in a split", SPLIT, listOf(SPLIT), OPS, listOf(CLEAR, OUT)),
            Case("a session in a workspace", HELD, listOf(HELD), OPS, listOf(CLEAR, LEAVE)),
            Case("an agent", ALONE.copy(agent = "claude"), listOf(ALONE), OPS, emptyList()),
            Case("an ended session", ALONE.copy(exited = NativeExit(code = 0)), listOf(ALONE), OPS, emptyList()),
            Case("herdr's pane", HERDRS, listOf(HERDRS, OTHER), OPS, listOf(CLEAR)),
            Case("herdr's pane, on a node that clears nothing", HERDRS, listOf(HERDRS), listOf("native.move"), emptyList()),
            Case("a muffit session", PaneInfo("01JNODE/m:1", "01JNODE", provider = "muffit"), listOf(OTHER), OPS, emptyList()),
        )
        var case by mutableStateOf(cases.first())
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                Box(Modifier.fillMaxSize()) {
                    PaneActionsSheet(Breakpoint.Portrait, case.pane, null, {}, {}, panes = case.panes, ops = case.ops)
                }
            }
        }
        for (next in cases) {
            case = next
            waitForIdle()
            assertEquals(next.rows, EVERY.filter { onAllNodesWithText(it).fetchSemanticsNodes().isNotEmpty() }, next.what)
        }
    }

    @Test
    fun clearingTakingOutAndLeavingAreOnePressEach() = runComposeUiTest {
        val sent = mutableListOf<ManageOp>()
        val pane = HELD.copy(tile = SPLIT.tile)
        sheet(pane, listOf(pane), sent)
        waitForIdle()
        listOf(CLEAR, OUT, LEAVE).forEach { press(it) }
        assertEquals(
            listOf(ManageOp.PaneClear(pane.id), ManageOp.NativeMove(pane.id), ManageOp.LeaveWorkspace(pane.id)),
            sent,
        )
    }

    @Test
    fun movingBesideAsksForTheSessionAndTheSide() = runComposeUiTest {
        val sent = mutableListOf<ManageOp>()
        sheet(ALONE, listOf(ALONE, OTHER, AWAY), sent)
        waitForIdle()
        press(BESIDE)
        press("Below it")
        onNodeWithContentDescription("Move beside logs", substring = true).performSemanticsAction(SemanticsActions.OnClick)
        waitForIdle()
        assertEquals(listOf<ManageOp>(ManageOp.NativeMove(ALONE.id, OTHER.id, SplitDirection.Down)), sent)
    }
}
