package dev.kampr.mosaic

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.window.ComposeViewport
import dev.kampr.conversation.ConversationSurfaces
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.Wire
import dev.kampr.terminal.TerminalSurfaces
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.w3c.dom.Element
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.time.Duration.Companion.seconds

private const val LEFT = "01JNODE/n:left"
private const val RIGHT = "01JNODE/n:right"
private const val FOOT = "01JNODE/n:foot"

private val TAB = """{"t":"herd","nodes":[{"id":"01JNODE","name":"comingclean","kind":"local"}],"panes":[
    {"id":"$LEFT","node_id":"01JNODE","provider":"native","tile":{"group":"g","path":[{"split":"right","ratio":500}]}},
    {"id":"$RIGHT","node_id":"01JNODE","provider":"native","tile":{"group":"g","path":[{"split":"right","ratio":500,"second":true},{"split":"down","ratio":500}]}},
    {"id":"$FOOT","node_id":"01JNODE","provider":"muffit","agent":"muffit","has_conversation":true,"caps":["convo"],"tile":{"group":"g","path":[{"split":"right","ratio":500,"second":true},{"split":"down","ratio":500,"second":true}]}}
]}"""

private fun putStage(style: String): Element = js(
    """(function () {
      var d = document.createElement('div');
      d.id = 'drop-stage';
      d.style.cssText = 'position:fixed;left:40px;top:30px;width:1000px;height:700px;' + style;
      document.body.appendChild(d);
      return d;
    })()""",
)

private fun removeStage(): Unit = js("{ var d = document.getElementById('drop-stage'); if (d) d.remove(); }")

// At a share of the stage's own box, as the browser would report a pointer there.
private fun dragAt(type: String, names: String, x: Double, y: Double): Unit = js(
    """{
      var stage = document.getElementById('drop-stage');
      var box = stage.getBoundingClientRect();
      var at = stage;
      stage.querySelectorAll('*').forEach(function (n) { if (n.shadowRoot) at = n.shadowRoot.querySelector('canvas'); });
      var data = new DataTransfer();
      names.split(',').forEach(function (name) { data.items.add(new File(['dropped'], name, { type: 'text/plain' })); });
      at.dispatchEvent(new DragEvent(type, {
        dataTransfer: data, bubbles: true, cancelable: true, composed: true,
        clientX: box.left + box.width * x, clientY: box.top + box.height * y,
      }));
    }""",
)

private suspend fun pause(ms: Long) = withContext(Dispatchers.Default) { delay(ms) }

private class Node : PaneIo {
    var readOnlyDevice by mutableStateOf(false)
    val got = mutableListOf<Pair<String, String?>>()
    override val readOnly: Boolean get() = readOnlyDevice

    override fun send(msg: ClientMsg) {
        if (msg !is ClientMsg.Paste) return
        got += msg.pane to msg.name
        assertEquals(msg.pane == FOOT, msg.id != null, "only a conversation's file rides on its reply")
    }

    override fun prefs(paneId: String) = PanePrefs()
}

@OptIn(ExperimentalComposeUiApi::class)
class BrowserMosaicDropTest {
    private val node = Node()
    private var mounted by mutableStateOf(true)
    private var covered by mutableStateOf(false)

    private fun inMosaic(style: String = "", block: suspend (MosaicState) -> Unit) = runTest(timeout = 60.seconds) {
        val scope = CoroutineScope(Job())
        val store = KamprStore()
        store.accept(requireNotNull(Wire.decode(TAB)))
        val mosaic = MosaicState(MemoryPrefs(), KamprConnection(scope, store))
        mosaic.arrange(listOf(LEFT, RIGHT, FOOT), false)
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        val tokens = KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Desk))
        val surfaces = TerminalSurfaces(ConversationSurfaces())
        try {
            ComposeViewport(putStage(style)) {
                CompositionLocalProvider(
                    LocalTokens provides tokens,
                    LocalPaneIo provides node,
                    LocalConnectionStatus provides ConnectionStatus.Live("full"),
                    LocalCovered provides covered,
                ) {
                    if (mounted) MosaicScreen(store, mosaic, store.herd.value, surfaces, {})
                }
            }
            pause(400)
            block(mosaic)
        } finally {
            mounted = false
            pause(100)
            removeStage()
            scope.cancel()
        }
    }

    // The browser hands a file's bytes over when it has read them, which on a busy machine is not soon.
    private suspend fun drop(x: Double, y: Double, names: String = "x.txt"): List<Pair<String, String?>> {
        val wanted = names.split(',').size
        dragAt("dragover", names, x, y)
        dragAt("drop", names, x, y)
        repeat(200) { if (node.got.size < wanted) pause(50) }
        pause(100)
        return node.got.toList().also { node.got.clear() }
    }

    private suspend fun refused(x: Double, y: Double) {
        dragAt("dragover", "x.txt", x, y)
        dragAt("drop", "x.txt", x, y)
        pause(400)
        assertEquals(emptyList(), node.got.toList(), "at $x,$y")
    }

    // The bodies, the headers, and a conversation: whichever cell had the focus.
    private suspend fun eachCellTakesItsOwn(mosaic: MosaicState) {
        for (focus in listOf(LEFT, RIGHT, FOOT)) {
            for ((cell, x, y) in listOf(
                Triple(LEFT, 0.2, 0.6),
                Triple(RIGHT, 0.8, 0.35),
                Triple(FOOT, 0.8, 0.8),
                Triple(FOOT, 0.7, 0.545),
            )) {
                mosaic.focus(focus)
                pause(100)
                assertEquals(listOf(cell to "x.txt"), drop(x, y), "at $x,$y with $focus focused")
                assertEquals(cell, mosaic.focused, "the cell a file was dropped on is the one in hand")
            }
        }
    }

    @Test
    fun aFileDroppedOnACellGoesToThatCellWhateverHasTheFocus() = inMosaic { eachCellTakesItsOwn(it) }

    @Test
    fun aPageThatIsScaledOrZoomedPutsTheDropWhereThePointerIs() = inMosaic("transform:scale(0.6);transform-origin:0 0;") { eachCellTakesItsOwn(it) }

    @Test
    fun everyFileOfADropGoesToTheOneCell() = inMosaic { mosaic ->
        mosaic.focus(LEFT)
        pause(100)
        assertEquals(setOf(RIGHT to "a.txt", RIGHT to "b.txt", RIGHT to "c.txt"), drop(0.8, 0.35, "a.txt,b.txt,c.txt").toSet())
    }

    @Test
    fun aDropOnNoCellGoesToTheFocusedOne() = inMosaic { mosaic ->
        for (focus in listOf(RIGHT, LEFT)) {
            mosaic.focus(focus)
            pause(100)
            assertEquals(listOf(focus to "x.txt"), drop(0.5, 0.02))
        }
    }

    @Test
    fun aCoveredMosaicTakesNoDrop() = inMosaic { mosaic ->
        mosaic.focus(LEFT)
        covered = true
        pause(100)
        for ((x, y) in listOf(0.2 to 0.6, 0.8 to 0.35, 0.8 to 0.8, 0.5 to 0.02)) refused(x, y)
        covered = false
        pause(100)
        assertEquals(listOf(RIGHT to "x.txt"), drop(0.8, 0.35))
    }

    @Test
    fun aReadOnlyDeviceDropsNothingInAnyCell() = inMosaic { _ ->
        node.readOnlyDevice = true
        pause(100)
        for ((x, y) in listOf(0.2 to 0.6, 0.8 to 0.35, 0.8 to 0.8, 0.5 to 0.02)) refused(x, y)
    }
}
