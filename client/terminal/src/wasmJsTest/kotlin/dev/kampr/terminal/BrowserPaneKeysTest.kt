package dev.kampr.terminal

import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.terminal.input.InputSink
import dev.kampr.terminal.input.Latches
import dev.kampr.terminal.input.PaneChord
import dev.kampr.terminal.input.PaneTextInput
import dev.kampr.terminal.input.focusInput
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private class Cell(val id: String) : PaneIo {
    val session = PaneSession(id)
    val sink = InputSink(id, this, Latches())
    val got = mutableListOf<String>()
    var repaints by mutableIntStateOf(0)

    override fun send(msg: ClientMsg) {
        when (msg) {
            is ClientMsg.InputText -> got += msg.text
            is ClientMsg.InputKeys -> got += msg.keys
            else -> Unit
        }
    }

    override fun prefs(paneId: String) = PanePrefs()
}

private var cells by mutableStateOf(emptyList<Cell>())
private var focused by mutableStateOf<Set<Cell>>(emptySet())

private fun composing(type: String, data: String) {
    js("globalThis.__kamprInput.el.dispatchEvent(new CompositionEvent(type, { data: data, bubbles: true }))")
}

private fun typeAtThePane(text: String) {
    js(
        """
        globalThis.__kamprInput.el.dispatchEvent(new InputEvent('beforeinput', {
            data: text, inputType: 'insertText', bubbles: true, cancelable: true,
        }))
        """,
    )
}

class BrowserPaneKeysTest {
    private val a = Cell("01JKAMPRNODE0000000000000/w1:p1")
    private val b = Cell("01JKAMPRNODE0000000000000/w1:p2")
    private val c = Cell("01JKAMPRNODE0000000000000/w1:p3")

    private fun aMosaic(block: suspend Page.() -> Unit) = runTest {
        cells = listOf(a, b, c)
        focused = emptySet()
        pretendDesk()
        val page = Page(
            HandDrivenPage(this) {
                for (cell in cells) {
                    key(cell) {
                        cell.repaints
                        PaneTextInput(cell.session, cell.sink, cell in focused, { cell.got += it.name }, Modifier)
                    }
                }
            },
        )
        try {
            page.settle()
            page.block()
        } finally {
            page.close()
            stopPretending()
            focusInput(false)
        }
    }

    // The renewal is a turn behind every change of focus, so a change has landed once one has run.
    private class Page(private val page: HandDrivenPage) {
        suspend fun settle() {
            page.settle()
            pause(TURN_MS)
        }

        fun close() = page.close()

        suspend fun focus(vararg on: Cell) {
            focused = on.toSet()
            settle()
        }
    }

    private fun heard() = listOf(a, b, c).map { cell -> cell.got.toList().also { cell.got.clear() } }

    private fun only(cell: Cell, vararg what: String) = listOf(a, b, c).map { if (it == cell) what.toList() else emptyList() }

    // The report: three panes in a mosaic, a click back to an earlier one, and nothing typed there
    // arrived until another pane took it.
    @Test
    fun whatIsTypedReachesTheFocusedCellWhicheverWayTheFocusMoved() = aMosaic {
        for (cell in listOf(c, a, b, a, c, b)) {
            focus(cell)
            typeIntoWhateverHasTheFocus("k")
            assertEquals(only(cell, "k"), heard())
        }
    }

    @Test
    fun aNamedKeyAndAPasteChordReachTheFocusedCellThroughARepaintOfTheOthers() = aMosaic {
        focus(c)
        focus(a)
        b.repaints++
        c.repaints++
        settle()
        assertTrue(inputFocused(), "the cell the focus came back to never took the keyboard")
        chordKey("V", ctrl = true, meta = false, shift = true)
        chordKey("Enter", ctrl = false, meta = false, shift = true)
        assertEquals(only(a, PaneChord.Paste.name, "shift+enter"), heard())
    }

    @Test
    fun whatIsTypedWithNoCellFocusedIsDroppedAndNotHeldForTheNext() = aMosaic {
        focus(b)
        focus()
        assertFalse(inputFocused(), "no cell is focused and the pane's input still has the keyboard")
        typeIntoWhateverHasTheFocus("x")
        typeAtThePane("y")
        focus(a)
        assertEquals(only(a), heard(), "what was typed at no pane was handed to the next one")
        typeIntoWhateverHasTheFocus("k")
        assertEquals(only(a, "k"), heard())
    }

    @Test
    fun aCellThatLeavesAfterTheNextTookTheKeysTakesNothingWithIt() = aMosaic {
        focus(b)
        focus(a, b)
        cells = listOf(a, c)
        settle()
        assertTrue(inputFocused())
        typeIntoWhateverHasTheFocus("k")
        assertEquals(only(a, "k"), heard())
    }

    @Test
    fun theLastCellLeavingLetsTheKeyboardGo() = aMosaic {
        focus(b)
        assertTrue(inputFocused())
        cells = emptyList()
        settle()
        assertFalse(inputFocused(), "no pane is on screen and the pane's input still has the keyboard")
    }

    @Test
    fun aCompositionBegunInOneCellIsNotFinishedInAnother() = aMosaic {
        focus(a)
        composing("compositionstart", "")
        composing("compositionupdate", "ka")
        assertEquals(only(a, "ka"), heard())
        focus(b)
        composing("compositionend", "")
        assertEquals(only(b), heard(), "the composition the other cell was sent was erased from this one")
        composing("compositionstart", "")
        composing("compositionupdate", "n")
        composing("compositionend", "n")
        assertEquals(only(b, "n"), heard())
    }
}

private const val TURN_MS = 20L
