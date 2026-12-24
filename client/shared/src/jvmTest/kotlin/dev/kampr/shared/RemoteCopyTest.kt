package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.LocalClipboardWrite
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.CopiedNotice
import dev.kampr.shared.ui.RemoteCopies
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals

@OptIn(ExperimentalTestApi::class)
class RemoteCopyTest {
    private val prefs = MemoryPrefs()
    private val copies = RemoteCopies(prefs)
    private val held = mutableListOf<String>()
    private var gesture = true

    private fun ComposeUiTest.show() = setContent {
        val write: suspend (androidx.compose.ui.platform.Clipboard, String) -> Boolean = { _, text -> gesture && held.add(text) }
        Bars {
            CompositionLocalProvider(LocalClipboardWrite provides write) {
                Box(Modifier.fillMaxSize()) { CopiedNotice(copies) }
            }
        }
    }

    private fun arrives(text: String?, shown: Boolean = true) = copies.arrived("devbox", text, 11, shown)

    @Test
    fun aCopyIsWrittenSaidAndGoneByItself() = runComposeUiTest {
        show()
        for (n in 1..2) {
            runOnIdle { arrives("from claude") }
            onNodeWithText("Copied from devbox").assertExists()
            assertEquals(List(n) { "from claude" }, held)
            mainClock.advanceTimeBy(3_000)
            onNodeWithText("Copied from devbox").assertDoesNotExist()
        }
    }

    @Test
    fun aBrowserThatRefusesIsOfferedOneTap() = runComposeUiTest {
        gesture = false
        show()
        runOnIdle { arrives("from claude") }
        onNodeWithText("devbox copied", substring = true).assertExists()
        gesture = true
        onNodeWithContentDescription("Copy it to this device").performClick()
        onNodeWithText("Copied from devbox").assertExists()
        assertEquals(listOf("from claude"), held)
    }

    @Test
    fun nothingIsTakenByAHiddenPageOrADeviceThatSaidNo() = runComposeUiTest {
        show()
        runOnIdle { arrives("hidden", shown = false) }
        runOnIdle {
            copies.use(false)
            arrives("unwanted")
        }
        waitForIdle()
        assertEquals(emptyList(), held)
        assertEquals(false, RemoteCopies(prefs).on)
    }

    @Test
    fun oneTooLargeToSendSaysSo() = runComposeUiTest {
        show()
        runOnIdle { arrives(null) }
        onNodeWithText("too much to send", substring = true).assertExists()
        assertEquals(emptyList(), held)
    }

    @Test
    fun theFrameIsReadOffTheWire() {
        assertEquals(ServerMsg.Copied("n/p", "hi", 2), Wire.decode("""{"t":"clipboard","pane":"n/p","text":"hi","bytes":2}"""))
        assertEquals(ServerMsg.Copied("n/p", null, 9), Wire.decode("""{"t":"clipboard","pane":"n/p","bytes":9}"""))
    }

    @Test
    fun theStoreHandsACopyOnUnderItsMachinesNameWhileThePageIsShown() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        val state = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        fun hears(frame: String) = state.store.accept(Wire.decode(frame) ?: error("undecodable"))
        hears("""{"t":"herd","nodes":[{"id":"n","name":"devbox","kind":"peer"}],"panes":[{"id":"n/p","node_id":"n"}]}""")
        state.store.looked(false)
        hears("""{"t":"clipboard","pane":"n/p","text":"hidden","bytes":6}""")
        assertEquals(null, state.copies.copy)
        state.store.looked(true)
        hears("""{"t":"clipboard","pane":"n/p","text":"shown","bytes":5}""")
        assertEquals("devbox" to "shown", state.copies.copy?.let { it.machine to it.text })
        scope.cancel()
    }
}
