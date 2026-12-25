package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.ActionStart
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CommandDeck
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.KField
import dev.kampr.shared.ui.KeyboardScreen
import dev.kampr.shared.ui.ManageLayer
import dev.kampr.shared.ui.PaletteHost
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.ui.Sheet
import dev.kampr.shared.ui.commandOf
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val A1 = "01JA/w1:p1"
private const val A2 = "01JA/w2:p1"
private const val B1 = "01JB/w1:p1"

private const val DESK_HELLO =
    """{"t":"hello","protocol":1,"node_id":"01JA","node_name":"alpha","build":"t","role":"full",""" +
        """"caps":{"manage":true,"find":true},"security":{"tier":0,"passkeys":false}}"""

private const val DESK_HERD =
    """{"t":"herd","nodes":[{"id":"01JA","name":"alpha","kind":"local","native":true,"ops":["pane.clear"]},{"id":"01JB","name":"beta","kind":"peer","ops":["pane.clear"]}],"panes":[""" +
        """{"id":"01JA/w1:p1","node_id":"01JA","workspace":"one","workspace_id":"01JA/w1","cwd":"/src"},""" +
        """{"id":"01JA/w2:p1","node_id":"01JA","workspace":"two","workspace_id":"01JA/w2","agent":"claude","converses":true,"has_conversation":true},""" +
        """{"id":"01JB/w1:p1","node_id":"01JB","workspace":"three","workspace_id":"01JB/w1","agent_status":"blocked","agent":"claude","converses":true}]}"""

private const val BEHIND = "something being written"

private class Herding(readOnly: Boolean = false, byMachine: Boolean = true) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
    val store = KamprStore()
    val app: AppState
    val deck: CommandDeck

    init {
        for (frame in listOf(if (readOnly) DESK_HELLO.replace("full", "readonly") else DESK_HELLO, DESK_HERD)) store.accept(Wire.decode(frame) ?: error("undecodable $frame"))
        val prefs = MemoryPrefs().apply {
            set("endpoint", "http://127.0.0.1:8790")
            set("token", "tok")
            if (byMachine) set("sessions.view", "machines")
        }
        app = AppState(scope, store, prefs, null)
        deck = CommandDeck(app, mosaic = true)
    }

    val pane: String? get() = (app.screen as? Screen.Pane)?.paneId

    fun use(block: (Herding) -> Unit) = try {
        block(this)
    } finally {
        scope.cancel()
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.show(deck: CommandDeck, keyboard: Boolean = true) {
    setContent {
        CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalHardKeyboard provides keyboard) {
            PaletteHost({ emptyList() }, {}, Modifier.size(900.dp, 800.dp), deck) {
                var text by remember { mutableStateOf("") }
                Box(Modifier.size(900.dp, 800.dp)) { KField(BEHIND, text, onText = { text = it }) }
            }
        }
    }
    onNodeWithContentDescription(BEHIND).performClick()
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.modShift(key: Key) {
    onNodeWithContentDescription(BEHIND).performKeyInput { withKeyDown(Key.CtrlLeft) { withKeyDown(Key.ShiftLeft) { pressKey(key) } } }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.hold(key: Key) {
    onNodeWithContentDescription(BEHIND).performKeyInput {
        withKeyDown(Key.CtrlLeft) {
            withKeyDown(Key.ShiftLeft) {
                keyDown(key)
                advanceEventTime(1_500)
                keyUp(key)
            }
        }
    }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
class CommandKeysTest {
    @Test
    fun theDefaultChordsMoveBetweenPanesFromInsideATextField() = Herding().use { herd ->
        runComposeUiTest {
            show(herd.deck)
            herd.app.openPane(A1, PaneView.Terminal)
            modShift(Key.Period)
            assertEquals(A2, herd.pane, "next pane")
            modShift(Key.Comma)
            assertEquals(A1, herd.pane, "previous pane")
            modShift(Key.A)
            assertEquals(B1, herd.pane, "the one that needs an answer")
            modShift(Key.L)
            assertEquals(A1, herd.pane, "last pane")
            modShift(Key.L)
            assertEquals(B1, herd.pane, "last pane, back again")
        }
    }

    @Test
    fun steppingFollowsTheSectionsWhileTheyAreTheListOnScreen() = Herding(byMachine = false).use { herd ->
        runComposeUiTest {
            show(herd.deck)
            for (pane in listOf(B1, A2, A1)) herd.app.openPane(pane, PaneView.Terminal)
            assertEquals(listOf(A2, B1), herd.app.sessions.sections.regulars)
            modShift(Key.Period)
            assertEquals(A2, herd.pane)
            modShift(Key.Period)
            assertEquals(B1, herd.pane)
        }
    }

    @Test
    fun aCommandWithNothingToDoLeavesItsKeyToTheField() = Herding().use { herd ->
        runComposeUiTest {
            show(herd.deck)
            assertTrue(!herd.deck.press(assertNotNull(commandOf("reply.focus")?.default)), "there is no reply box to write in")
            assertTrue(!herd.deck.press(assertNotNull(commandOf("pane.close")?.default)), "there is no pane to close")
            var replied = 0
            herd.deck.recording = { replied++ }
            modShift(Key.F)
            herd.deck.recording = null
            assertEquals(1, replied, "a key being recorded ran a command instead")
        }
    }

    @Test
    fun aHeldChordRunsItsCommandOnceUnlessItSteps() = Herding().use { herd ->
        val ran = mutableListOf<String>()
        for (id in listOf("reply.focus", "pane.next")) herd.deck.hooks.add(id) { ran += id }
        runComposeUiTest {
            show(herd.deck)
            hold(Key.Apostrophe)
            assertEquals(listOf("reply.focus"), ran)
            ran.clear()
            modShift(Key.Apostrophe)
            modShift(Key.Apostrophe)
            assertEquals(2, ran.size, "pressed again, it runs again")
            ran.clear()
            hold(Key.Period)
            assertTrue(ran.size > 2, "next stops at ${ran.size}")
        }
        val close = assertNotNull(commandOf("pane.close")?.default)
        assertTrue(!herd.deck.press(close) && !herd.deck.press(close, repeat = true), "what was not taken is not taken held")
    }

    @Test
    fun theCommandsCallTheActionsTheAppAlreadyHas() = Herding().use { herd ->
        val (app, deck) = herd.app to herd.deck
        app.openPane(A1, PaneView.Terminal)
        assertTrue(deck.run("machine.next"))
        assertEquals(B1, herd.pane)
        assertTrue(deck.run("machine.previous"))
        assertEquals(A1, herd.pane)
        assertTrue(!deck.run("view.toggle"), "a shell has one view")

        assertTrue(deck.run("pane.close"))
        assertEquals(Sheet.Actions(A1, ActionStart.Close), app.sheet, "closing asks first")
        assertTrue(deck.run("pane.rename"))
        assertEquals(Sheet.Actions(A1, ActionStart.Rename), app.sheet)
        assertTrue(deck.run("new.sheet"))
        assertEquals(Sheet.New("01JA", A1), app.sheet)
        app.closeSheet()
        assertTrue(deck.run("pane.find"))
        assertEquals(A1, app.findingOn)
        assertTrue(deck.run("pane.files"))
        assertEquals(FilesPlace.Dir("01JA", A1, "/src"), app.files.single())
        app.closeFiles()
        assertTrue(deck.run("view.sidebar"))
        assertTrue(app.sidebarCollapsed)

        app.openPane(A2, PaneView.Terminal)
        assertTrue(!deck.run("pane.clear"), "an agent's screen is its own")
        assertTrue(deck.run("view.toggle"))
        assertEquals(PaneView.Conversation, (app.screen as Screen.Pane).view)

        app.showing(listOf(A1, A2), A2)
        assertTrue(deck.run("mosaic.open"))
        assertEquals(A2, app.paneInHand)
        assertTrue(deck.run("mosaic.zoom"))
        assertEquals(A2, herd.pane, "zoomed")
        assertTrue(deck.run("mosaic.zoom"))
        assertEquals(Screen.Mosaic, app.screen, "and put back")
        assertTrue(deck.run("app.settings"))
        assertEquals(Screen.Setup, app.screen)
    }

    @Test
    fun aDeviceThatMayOnlyLookIsOfferedNothingThatWrites() = Herding(readOnly = true).use { herd ->
        herd.app.openPane(A1, PaneView.Terminal)
        val offered = herd.deck.offered().map { it.id }
        for (id in listOf("pane.close", "pane.rename", "pane.clear", "pane.split-right", "session.new", "new.sheet", "pane.files")) assertTrue(id !in offered, id)
        assertTrue("pane.next" in offered)
    }

    @Test
    fun closeOpensOnTheQuestionAndNeverCloses() = Herding().use { herd ->
        runComposeUiTest {
            herd.app.openPane(A1, PaneView.Terminal)
            herd.deck.run("pane.close")
            setContent {
                CompositionLocalProvider(LocalTokens provides phoneTokens()) {
                    Box(Modifier.size(900.dp, 800.dp)) { ManageLayer(herd.app, herd.store.herd.value, Breakpoint.Desktop) }
                }
            }
            onNodeWithText("Close this pane?").assertExists()
        }
    }

    @Test
    fun theirChordsAreInThePaletteAndAPrefixLeavesOnlyCommands() = Herding().use { herd ->
        runComposeUiTest {
            show(herd.deck)
            herd.app.openPane(A1, PaneView.Terminal)
            modShift(Key.Semicolon)
            onNodeWithContentDescription("Next pane, Panes, Ctrl+Shift+.", substring = true).performScrollTo().assertExists()
            onNodeWithContentDescription("Search panes and places").performTextInput("rename")
            onNodeWithContentDescription("1: Rename pane", substring = true).performClick()
            waitForIdle()
            assertEquals(Sheet.Actions(A1, ActionStart.Rename), herd.app.sheet, "a command is run by a tap")
            assertNull(herd.deck.palette)
        }
    }

    @Test
    fun aPhoneRunsCommandsByTapAndIsShownNoKeys() = Herding().use { herd ->
        runComposeUiTest {
            show(herd.deck, keyboard = false)
            runOnIdle { herd.deck.palette = ">" }
            waitForIdle()
            onNodeWithContentDescription("Pane, Go", substring = true).assertDoesNotExist()
            assertTrue(onAllNodesWithContentDescription("Ctrl+", substring = true).fetchSemanticsNodes().isEmpty())
            assertTrue(onAllNodesWithContentDescription("Keyboard help", substring = true).fetchSemanticsNodes().isEmpty())
            onNodeWithContentDescription("Herd, Go to", substring = true).performClick()
            waitForIdle()
            assertEquals(Screen.Herd, herd.app.screen)
        }
    }

    @Test
    fun theHelpListsTheKeysAsTheyAreNow() = Herding().use { herd ->
        runComposeUiTest {
            show(herd.deck)
            herd.deck.keys.clear(assertNotNull(commandOf("pane.next")))
            onNodeWithContentDescription(BEHIND).performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Slash) } }
            waitForIdle()
            onNodeWithContentDescription("Previous pane: Ctrl+Shift+,").assertExists()
            assertTrue(onAllNodesWithContentDescription("Next pane:", substring = true).fetchSemanticsNodes().isEmpty())
        }
    }
}

@OptIn(ExperimentalTestApi::class)
class KeyboardScreenTest {
    private fun ComposeUiTest.screen(deck: CommandDeck) {
        setContent {
            CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalHardKeyboard provides true) {
                PaletteHost({ emptyList() }, {}, Modifier.size(900.dp, 800.dp), deck) { KeyboardScreen(deck, {}) }
            }
        }
        waitForIdle()
    }

    @Test
    fun aButtonAsWideAsItsWordsKeepsThemOffItsEdges() = runComposeUiTest {
        Herding().use { herding ->
            screen(herding.deck)
            for ((label, words) in listOf("Record a key for Herd" to "Set", "Record a key for Go to anything" to "Change", "Leave Go to anything with no key" to "Clear")) {
                val button = onNodeWithContentDescription(label).apply { performScrollTo() }.getBoundsInRoot()
                val text = onAllNodesWithText(words, useUnmergedTree = true).fetchSemanticsNodes().map { it.boundsInRoot }
                val mine = text.first { button.top.value * density.density <= it.top && it.bottom <= button.bottom.value * density.density }
                val side = mine.left / density.density - button.left.value
                assertTrue(side >= 10f, "$words sits $side dp from its button's edge")
            }
        }
    }

    private fun ComposeUiTest.press(label: String) {
        onNodeWithContentDescription(label).apply { val _ = runCatching { performScrollTo() } }.performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.chord(key: Key, shift: Boolean = true) {
        onRoot().performKeyInput {
            withKeyDown(Key.CtrlLeft) { if (shift) withKeyDown(Key.ShiftLeft) { pressKey(key) } else pressKey(key) }
        }
        waitForIdle()
    }

    private fun ComposeUiTest.says(text: String) = onNodeWithContentDescription(text, substring = true).assertExists()

    @Test
    fun aKeyIsRecordedRefusedTakenClearedAndReset() = runComposeUiTest {
        val deck = CommandDeck()
        screen(deck)
        press("Record a key for Next pane")
        chord(Key.C, shift = false)
        says("goes to the program in a terminal")
        chord(Key.H)
        says("Next pane: Ctrl+Shift+H")

        press("Record a key for Next pane")
        chord(Key.F)
        says("Ctrl+Shift+F is already Find in pane.")
        says("Next pane: Ctrl+Shift+H")
        press("Take the key from Find in pane for Next pane")
        says("Next pane: Ctrl+Shift+F")
        says("Find in pane: no key")

        press("Put back the default key for Find in pane")
        onNodeWithText("The same key as Find in pane.").assertExists()
        press("Leave Next pane with no key")
        says("Next pane: no key")
        press("Put every key back to its default")
        says("Next pane: Ctrl+Shift+.")
        assertNull(deck.recording)
    }

    @Test
    fun escapeStopsRecordingAndTheSearchFindsByNameAndByKey() = runComposeUiTest {
        val deck = CommandDeck()
        screen(deck)
        press("Record a key for Next pane")
        onRoot().performKeyInput { pressKey(Key.Escape) }
        waitForIdle()
        assertNull(deck.recording)
        onAllNodesWithContentDescription("Search the commands").onFirst().performTextInput("ctrl+shift+y")
        waitForIdle()
        says("Switch terminal and conversation: Ctrl+Shift+Y")
        assertTrue(onAllNodesWithContentDescription("Next pane:", substring = true).fetchSemanticsNodes().isEmpty())
    }
}
