package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.Billing
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.SessionFacts
import dev.kampr.shared.wire.Task
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlin.test.Test
import kotlin.test.assertEquals

private const val PANE = "01JKAMPRNODE0000000000000/n:01kamprcovers"

private fun handOver(gesture: String): Unit = js(
    """
    {
      var data = new DataTransfer();
      data.items.add(new File(['x'], gesture + '.txt', { type: 'text/plain' }));
      var event = gesture === 'drop'
        ? new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true })
        : new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
    }
    """,
)

private class Heard : PaneIo {
    val files = mutableListOf<String?>()

    override fun send(msg: ClientMsg) {
        if (msg is ClientMsg.Paste) files += msg.name
    }

    override fun prefs(paneId: String) = PanePrefs()
}

@OptIn(ExperimentalTestApi::class)
class BrowserCoveredFilesTest {
    private val io = Heard()
    private var sheet by mutableStateOf(false)
    private var opening by mutableIntStateOf(0)

    // Real milliseconds between the frames: the bytes are read by the browser, on no test's clock.
    private suspend fun ComposeUiTest.settle() = repeat(6) {
        withContext(Dispatchers.Default) { delay(40) }
        repeat(5) { mainClock.advanceTimeByFrame() }
    }

    private suspend fun ComposeUiTest.heard(): Set<String?> {
        handOver("paste")
        handOver("drop")
        settle()
        return io.files.toSet().also { io.files.clear() }
    }

    private suspend fun ComposeUiTest.press(label: String) {
        onNodeWithContentDescription(label, substring = true).performClick()
        settle()
    }

    @Test
    fun whateverCoversTheConversationKeepsItFromFiles() = runComposeUiTest {
        mainClock.autoAdvance = false
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        val tokens = KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Phone))
        val store = KamprStore()
        store.accept(ServerMsg.ConvoTasks(PANE, listOf(Task("a1", "agent", title = "Explore"), Task("s1", "shell", call = "npm run dev"))))
        store.accept(ServerMsg.ConvoSession(PANE, SessionFacts("s1", model = "claude-sonnet-4-5", billing = Billing(provider = "Anthropic", key = "work"))))
        val info = PaneInfo(id = PANE, nodeId = "01JKAMPRNODE0000000000000", agent = "claude", agentStatus = "idle", hasConversation = true)
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokens,
                LocalPaneIo provides io,
                LocalConnectionStatus provides ConnectionStatus.Live("full"),
                LocalSafeArea provides SafeArea(top = 0.dp, bottom = 0.dp),
                LocalCovered provides sheet,
            ) {
                Box(Modifier.size(411.dp, 914.dp)) { key(opening) { ConversationView(store.pane(PANE), info, Modifier) } }
            }
        }
        settle()
        val covers = listOf<Pair<String, suspend () -> Unit>>(
            "a sheet of the app's" to { sheet = true },
            "the session sheet" to { press("Open the session details") },
            "the usage sheet" to { press("Show the usage") },
            "a task's output" to {
                press("Show the activity")
                press("Open npm run dev")
            },
            "a worker's conversation" to {
                press("Show the activity")
                press("Open Explore")
            },
        )
        for ((what, cover) in covers) {
            assertEquals(setOf<String?>("paste.txt", "drop.txt"), heard(), "with nothing over it, before $what")
            cover()
            settle()
            assertEquals(emptySet(), heard(), "under $what")
            sheet = false
            opening++
            settle()
        }
    }
}
