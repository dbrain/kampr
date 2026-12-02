package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CommandPalette
import dev.kampr.shared.ui.ConnectPanel
import dev.kampr.shared.ui.FindSheet
import dev.kampr.shared.ui.NewSheet
import dev.kampr.shared.ui.PaletteField
import dev.kampr.shared.ui.PaletteItem
import dev.kampr.shared.ui.PaletteTarget
import dev.kampr.shared.ui.RenamePage
import dev.kampr.shared.ui.RunSheet
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals

private const val COMMAND = "pacman -Syu"
private const val SEARCH = "Search panes and places"
private val ITEMS = listOf("alpha", "beta").map { PaletteItem(it, "", PaletteTarget.OpenPane(it), listOf(PaletteField(it, 1))) }

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.show(content: @Composable () -> Unit) {
    setContent { Bars { Box(Modifier.size(420.dp, 900.dp)) { content() } } }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
class SubmittingWhatIsTypedTest {
    @Test
    fun theFleetsCommandRunsAsTyped() {
        for (press in listOf(COMMAND, "Run on 2 machines")) {
            runComposeUiTest {
                val ran = mutableListOf<String>()
                show { RunSheet(2, ServerMsg.FleetBook(), null, Breakpoint.Portrait, {}, { ran += it }, {}) }
                onNodeWithContentDescription(COMMAND).performTextInput("rm")
                typeAndPress(COMMAND, " -i x", press)
                assertEquals(listOf("rm -i x"), ran, press)
            }
        }
    }

    @Test
    fun aFleetCommandWhoseQuoteWasJustLeftOpenDoesNotRun() = runComposeUiTest {
        val ran = mutableListOf<String>()
        show { RunSheet(2, ServerMsg.FleetBook(), null, Breakpoint.Portrait, {}, { ran += it }, {}) }
        onNodeWithContentDescription(COMMAND).performTextInput("echo hi")
        typeAndPress(COMMAND, " 'and")
        assertEquals(emptyList(), ran)
    }

    @Test
    fun aFleetCommandIsSavedAsTyped() = runComposeUiTest {
        val asked = mutableListOf<ManageOp>()
        show { RunSheet(2, ServerMsg.FleetBook(), null, Breakpoint.Portrait, {}, {}, { asked += it }) }
        onNodeWithContentDescription(COMMAND).performTextInput("rm")
        typeAndPress(COMMAND, " -i x", "Save rm")
        assertEquals(listOf<ManageOp>(ManageOp.FleetSave(args = listOf("rm -i x"), label = null)), asked)
    }

    @Test
    fun aRenameTakesTheNameAsTyped() {
        val field = "New name for this pane"
        for (press in listOf(field, "Save the new name for this pane")) {
            runComposeUiTest {
                val named = mutableListOf<String?>()
                show { Column { RenamePage("pane", "w1:p1", "a", false, false, {}, {}, { named += it }) } }
                typeAndPress(field, "bc", press)
                assertEquals(listOf<String?>("abc"), named, press)
            }
        }
    }

    @Test
    fun aScrollbackSearchIsForWhatIsTyped() {
        val field = "What to look for in this pane's whole scrollback"
        for (press in listOf(field, "Search this pane's whole scrollback")) {
            runComposeUiTest {
                val asked = mutableListOf<String>()
                show { FindSheet("p", "p", Breakpoint.Portrait, null, { asked += it }, {}) }
                onNodeWithContentDescription(field).performTextInput("pan")
                typeAndPress(field, "ic", press)
                assertEquals(listOf("panic"), asked, press)
            }
        }
    }

    @Test
    fun theNodeDialledIsTheAddressAsTyped() {
        val field = "Node address"
        for (press in listOf(field, "Connect to this node", "Sign in to this node with a passkey")) {
            runComposeUiTest {
                val dialled = mutableListOf<Endpoint>()
                show { ConnectPanel(null, null, { dialled += it }, { dialled += it }) }
                onNodeWithContentDescription(field).performTextInput("192.168.1.24:87")
                typeAndPress(field, "90", press)
                assertEquals(listOf(Endpoint("http://192.168.1.24:8790")), dialled, press)
            }
        }
    }

    @Test
    fun thePalettePicksFromWhatIsTyped() {
        for (press in listOf<ComposeUiTest.() -> Unit>({ typeAndPress(SEARCH, "beta") }, { typeAndReturn(SEARCH, "beta") })) {
            runComposeUiTest {
                val picked = mutableListOf<PaletteTarget>()
                show { CommandPalette(ITEMS, { picked += it }, {}) }
                press()
                assertEquals(listOf<PaletteTarget>(PaletteTarget.OpenPane("beta")), picked)
            }
        }
    }

    @Test
    fun aDigitThatJumpsInThePaletteIsNotPickedAgainByTheReturnBehindIt() {
        for (press in listOf<ComposeUiTest.() -> Unit>({ typeAndPress(SEARCH, "2") }, { typeAndReturn(SEARCH, "2") })) {
            runComposeUiTest {
                val picked = mutableListOf<PaletteTarget>()
                show { CommandPalette(ITEMS, { picked += it }, {}) }
                press()
                assertEquals(listOf<PaletteTarget>(PaletteTarget.OpenPane("beta")), picked)
            }
        }
    }

    @Test
    fun theNewSheetSendsEveryFieldAsTyped() {
        val node = NodeInfo(id = "01JNODE", name = "comingclean", kind = "local", native = true)
        for ((field, wanted) in listOf(
            "Command" to ManageOp.NativeCreate(node.id, command = "words"),
            "Directory" to ManageOp.NativeCreate(node.id, cwd = "words"),
            "Label" to ManageOp.NativeCreate(node.id, label = "words"),
        )) {
            runComposeUiTest {
                val sent = mutableListOf<ManageOp>()
                show { NewSheet(Breakpoint.Portrait, node, null, listOf(node), null, null, { sent += it }, {}, {}, {}) }
                onNodeWithContentDescription("Kampr session,", substring = true).performSemanticsAction(SemanticsActions.OnClick)
                waitForIdle()
                typeAndPress(field, "words", "Start Kampr session")
                assertEquals(listOf<ManageOp>(wanted), sent, field)
            }
        }
    }

    @Test
    fun theNewSheetMakesTheWorktreeAsTyped() {
        val node = NodeInfo(id = "01JNODE", name = "comingclean", kind = "local", native = true, herdr = true, ops = listOf("worktree.list"))
        runComposeUiTest {
            val sent = mutableListOf<ManageOp>()
            show { NewSheet(Breakpoint.Portrait, node, null, listOf(node), null, null, { sent += it }, {}, {}, {}) }
            onNodeWithContentDescription("Kampr worktree,", substring = true).performSemanticsAction(SemanticsActions.OnClick)
            waitForIdle()
            onNodeWithContentDescription("Branch").performTextInput("feat")
            waitForIdle()
            typeAndPress("Branch", "/x", "Create worktree")
            assertEquals(listOf("feat/x"), sent.map { (it as ManageOp.WorktreeCreate).branch })
        }
    }
}
