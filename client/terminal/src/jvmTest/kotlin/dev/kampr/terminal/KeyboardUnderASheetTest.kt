package dev.kampr.terminal

import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.SoftwareKeyboardController
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.ui.SafeArea
import dev.kampr.terminal.guard.HeldSubmit
import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private class ShownKeyboard : SoftwareKeyboardController {
    var up = false

    override fun show() {
        up = true
    }

    override fun hide() {
        up = false
    }
}

private class Covering(val session: PaneSession, val covered: MutableState<Boolean>)

// Everything that covers a pane, by what opens and closes it.
private val COVERS: Map<String, Covering.(Boolean) -> Unit> = mapOf(
    "the Programs sheet" to { covered.value = it },
    "the grid's menu" to { session.view.menuAt = if (it) Offset(80f, 160f) else null },
    "the zoom sheet" to { session.view.sheetOpen = it },
    "a held command" to { session.confirm.held = if (it) HeldSubmit("removes files", "rm -rf /", "\r", false) else null },
)

@OptIn(ExperimentalTestApi::class)
private class KeyedPane(private val ui: ComposeUiTest) {
    val session = PaneSession(Phone.PANE)
    val keyboard = ShownKeyboard()
    val over = Covering(session, mutableStateOf(false))
    private val bars: MutableState<SafeArea> = ui.phoneTerminal(Phone.shell(), session, keyboard = keyboard, covered = over.covered)

    // Android answers a show or a hide by moving its inset.
    fun settle() {
        ui.waitForIdle()
        bars.value = if (keyboard.up) Phone.KEYBOARD else Phone.BARS
        ui.waitForIdle()
    }

    fun idle() = ui.waitForIdle()

    fun pass(ms: Long) = ui.mainClock.advanceTimeBy(ms)

    fun closedBeforeItFell(cover: () -> Unit) {
        ui.mainClock.autoAdvance = false
        cover()
        pass(100)
        bars.value = Phone.BARS
        pass(100)
        ui.mainClock.autoAdvance = true
    }

    fun raise() {
        session.openKeyboard()
        settle()
        assertTrue(keyboard.up, "the pane never raised the keyboard")
    }

    fun putAwayBySystem() {
        keyboard.up = false
        settle()
    }
}

@OptIn(ExperimentalTestApi::class)
class KeyboardUnderASheetTest {
    @Test
    fun aKeyboardThatWasUpComesBackWhenWhatCoveredThePaneCloses() = each { name, pane, cover ->
        pane.raise()
        pane.over.cover(true)
        pane.settle()
        assertFalse(pane.keyboard.up, "$name left the keyboard up over itself")
        pane.over.cover(false)
        pane.settle()
        assertTrue(pane.keyboard.up, "the keyboard stayed down after $name closed")
        assertTrue(pane.session.keyboardOpen, name)
    }

    // The inset falls a few frames after the hide, by when a quick press has closed it again.
    @Test
    fun aCoverClosedBeforeTheKeyboardHasFinishedFallingStillGivesItBack() = each { name, pane, cover ->
        pane.raise()
        pane.over.cover(true)
        pane.idle()
        pane.closedBeforeItFell { pane.over.cover(false) }
        pane.settle()
        assertTrue(pane.session.keyboardOpen, name)
        assertTrue(pane.keyboard.up, "the keyboard stayed down after $name closed")
    }

    @Test
    fun aKeyboardThatWasDownStaysDown() = each { name, pane, cover ->
        pane.over.cover(true)
        pane.settle()
        pane.over.cover(false)
        pane.settle()
        assertFalse(pane.keyboard.up, "$name raised a keyboard nobody had up")
        assertFalse(pane.session.keyboardOpen, name)
    }

    @Test
    fun aKeyboardTheOperatorPutAwayStaysAway() = each { name, pane, cover ->
        pane.raise()
        pane.putAwayBySystem()
        assertFalse(pane.session.keyboardOpen, name)
        pane.over.cover(true)
        pane.settle()
        pane.over.cover(false)
        pane.settle()
        assertFalse(pane.keyboard.up, "$name brought back a keyboard that had been put away")
    }

    @Test
    fun puttingItAwayAfterACoverHasClosedIsStillHeard() = each { name, pane, cover ->
        pane.raise()
        pane.over.cover(true)
        pane.settle()
        pane.over.cover(false)
        pane.settle()
        pane.putAwayBySystem()
        assertFalse(pane.session.keyboardOpen, "after $name the pane no longer hears the keyboard put away")
    }

    // A hide taken back before the inset reached the bottom never says it fell.
    @Test
    fun aCoverClosedBeforeTheKeyboardMovedLeavesTheNextDismissalHeard() = each { name, pane, cover ->
        pane.raise()
        pane.over.cover(true)
        pane.idle()
        pane.over.cover(false)
        pane.idle()
        pane.pass(2_000)
        pane.putAwayBySystem()
        assertFalse(pane.session.keyboardOpen, "after $name the pane no longer hears the keyboard put away")
    }

    private fun each(check: (String, KeyedPane, Covering.(Boolean) -> Unit) -> Unit) {
        for ((name, cover) in COVERS) runComposeUiTest { check(name, KeyedPane(this), cover) }
    }
}
