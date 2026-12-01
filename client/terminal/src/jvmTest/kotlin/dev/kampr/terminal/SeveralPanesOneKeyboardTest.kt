package dev.kampr.terminal

import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.SoftwareKeyboardController
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.terminal.input.FieldTextInput
import dev.kampr.terminal.input.InputSink
import dev.kampr.terminal.input.Latches
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private class FieldCell(id: String) : PaneIo {
    val session = PaneSession(id)
    val sink = InputSink(id, this, Latches())
    val got = mutableListOf<String>()

    override fun send(msg: ClientMsg) {
        if (msg is ClientMsg.InputText) got += msg.text
    }

    override fun prefs(paneId: String) = PanePrefs()
}

private class SoftKeys : SoftwareKeyboardController {
    var up = false

    override fun show() {
        up = true
    }

    override fun hide() {
        up = false
    }
}

@OptIn(ExperimentalTestApi::class)
class SeveralPanesOneKeyboardTest {
    private val cells = List(3) { FieldCell("01JKAMPRNODE0000000000000/w1:p$it") }
    private val soft = SoftKeys()
    private var focused by mutableStateOf<Int?>(null)

    private fun ComposeUiTest.mosaic() {
        setContent {
            CompositionLocalProvider(LocalSoftwareKeyboardController provides soft) {
                Column {
                    cells.forEachIndexed { at, cell ->
                        FieldTextInput(cell.session, cell.sink, enabled = focused == at, onChord = {}, modifier = Modifier)
                    }
                }
            }
        }
        waitForIdle()
    }

    private fun ComposeUiTest.tap(at: Int) {
        focused = at
        cells[at].session.openKeyboard()
        waitForIdle()
    }

    @Test
    fun theKeyboardStaysUpAndItsKeysFollowTheFocusWhicheverWayItMoved() = runComposeUiTest {
        mosaic()
        for (at in listOf(2, 0, 1, 0, 2, 1)) {
            tap(at)
            assertTrue(soft.up, "a cell the focus left put away the keyboard of the one it went to")
            onRoot().performKeyInput { pressKey(Key.Enter) }
            assertEquals(cells.indices.map { if (it == at) listOf("\r") else emptyList() }, cells.map { it.got.toList() })
            cells.forEach { it.got.clear() }
        }
    }

    @Test
    fun theKeyboardGoesWhenNoCellWantsIt() = runComposeUiTest {
        mosaic()
        tap(1)
        focused = null
        waitForIdle()
        assertFalse(soft.up)
        tap(0)
        cells[0].session.closeKeyboard()
        waitForIdle()
        assertFalse(soft.up)
    }
}
