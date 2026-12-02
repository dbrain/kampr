package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.ComposeViewport
import dev.kampr.shared.platform.DropArea
import dev.kampr.shared.platform.PastedFiles
import dev.kampr.shared.platform.dropArea
import dev.kampr.shared.platform.rememberDropArea
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.w3c.dom.Element
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlin.time.Duration.Companion.seconds

private fun putStage(style: String): Element = js(
    """(function () {
      var d = document.createElement('div');
      d.id = 'drop-stage';
      d.style.cssText = 'position:absolute;left:30px;top:20px;width:400px;height:200px;' + style;
      document.body.appendChild(d);
      return d;
    })()""",
)

private fun removeStage(): Unit = js(
    "{ var d = document.getElementById('drop-stage'); if (d) d.remove(); document.body.style.height = ''; window.scrollTo(0, 0); }",
)

private fun pretendDensity(to: Double): Unit = js("{ Object.defineProperty(window, 'devicePixelRatio', { value: to, configurable: true }); }")

private fun canvasWidth(): Int = js(
    """(function () {
      var width = 0;
      document.getElementById('drop-stage').querySelectorAll('*').forEach(function (n) { if (n.shadowRoot) width = n.shadowRoot.querySelector('canvas').width; });
      return width;
    })()""",
)

private fun scrollThePage(): Unit = js("{ document.body.style.height = '5000px'; window.scrollTo(0, 90); }")

// What a real drag is: the deepest thing under the pointer hears it, and the page is told where the
// pointer is in its own pixels.
private fun drag(type: String, names: String, x: Double, y: Double, staying: Boolean): JsString = js(
    """(function () {
      var stage = document.getElementById('drop-stage');
      var box = stage.getBoundingClientRect();
      var at = stage;
      stage.querySelectorAll('*').forEach(function (n) { if (n.shadowRoot) at = n.shadowRoot.querySelector('canvas'); });
      if (x < 0) at = document.body;
      var data = new DataTransfer();
      names.split(',').forEach(function (name) {
        if (name) data.items.add(new File(['dropped'], name, { type: 'text/plain' })); else data.setData('text/plain', 'words');
      });
      // A DataTransfer no real drag made keeps no effect.
      var effect = 'none';
      Object.defineProperty(data, 'dropEffect', { get: function () { return effect; }, set: function (to) { effect = to; } });
      var event = new DragEvent(type, {
        dataTransfer: data, bubbles: true, cancelable: true, composed: true,
        clientX: box.left + box.width * x, clientY: box.top + box.height * y,
        relatedTarget: staying ? document.body : null,
      });
      at.dispatchEvent(event);
      return (event.defaultPrevented ? 'taken ' : 'left ') + effect;
    })()""",
)

private suspend fun pause(ms: Long) = withContext(Dispatchers.Default) { delay(ms) }

@OptIn(ExperimentalComposeUiApi::class)
class BrowserDropTest {
    private val got = mutableListOf<Pair<String, String?>>()
    private val areas = mutableMapOf<String, DropArea>()
    private var mounted by mutableStateOf(true)
    private var covered by mutableStateOf(emptySet<String>())
    private var takes by mutableStateOf(setOf("a", "b"))
    private var focused by mutableStateOf("a")

    // Two surfaces side by side, sixteen pixels of nothing round and between them.
    private fun page(style: String = "", density: Double = 1.0, block: suspend () -> Unit) = runTest(timeout = 30.seconds) {
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        val tokens = KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Desk))
        pretendDensity(density)
        try {
            ComposeViewport(putStage(style)) {
                CompositionLocalProvider(LocalTokens provides tokens) {
                    if (mounted) {
                        Row {
                            for (name in listOf("a", "b")) {
                                val area = rememberDropArea { focused = name }
                                areas[name] = area
                                PastedFiles(focused == name, name in covered, area, name in takes) { got += name to it.name }
                                Box(Modifier.weight(1f).fillMaxHeight().padding(16.dp).dropArea(area))
                            }
                        }
                    }
                }
            }
            pause(200)
            block()
        } finally {
            mounted = false
            pause(50)
            removeStage()
            pretendDensity(1.0)
        }
    }

    private fun over(x: Double, y: Double, names: String = "x.txt") = drag("dragover", names, x, y, true).toString()
    private fun lit() = areas.filterValues { it.over }.keys

    private suspend fun dropped(x: Double, y: Double, names: String = "x.txt"): List<Pair<String, String?>> {
        drag("drop", names, x, y, true)
        pause(200)
        return got.toList().also { got.clear() }
    }

    private suspend fun theOneUnderThePointer() {
        for (focus in listOf("a", "b")) {
            for ((x, y, to) in listOf(Triple(0.05, 0.1, "a"), Triple(0.45, 0.9, "a"), Triple(0.55, 0.1, "b"), Triple(0.95, 0.9, "b"))) {
                focused = focus
                pause(50)
                assertEquals("taken copy", over(x, y))
                assertEquals(setOf(to), lit(), "lit at $x,$y")
                assertEquals(listOf<Pair<String, String?>>(to to "x.txt"), dropped(x, y), "at $x,$y with $focus focused")
                assertEquals(emptySet(), lit(), "still lit once it was dropped")
                assertEquals(to, focused)
            }
        }
    }

    @Test
    fun aDropIsTheSurfacesUnderThePointerAndLightsItOnTheWay() = page { theOneUnderThePointer() }

    @Test
    fun aDropOnAScaledPageIsTheSurfacesUnderThePointer() = page("transform:scale(1.5);transform-origin:0 0;") { theOneUnderThePointer() }

    @Test
    fun aDropOnAZoomedPageIsTheSurfacesUnderThePointer() = page("zoom:0.8;") { theOneUnderThePointer() }

    @Test
    fun aDropOnADenseDisplayIsTheSurfacesUnderThePointer() = page(density = 2.5) {
        assertEquals(1000, canvasWidth(), "the canvas is not as dense as the display")
        theOneUnderThePointer()
    }

    @Test
    fun aDropOnAScrolledPageIsTheSurfacesUnderThePointer() = page("height:400px;") {
        scrollThePage()
        theOneUnderThePointer()
    }

    @Test
    fun aDragMovesTheLightAndTakesItOutOfThePageWithIt() = page {
        over(0.2, 0.5)
        assertEquals(setOf("a"), lit())
        over(0.8, 0.5)
        assertEquals(setOf("b"), lit())
        drag("dragleave", "x.txt", 0.8, 0.5, true)
        assertEquals(setOf("b"), lit(), "passing between two parts of the page put the light out")
        drag("dragleave", "x.txt", 0.8, 0.5, false)
        assertEquals(emptySet(), lit(), "the drag left the page and its light stayed")
        assertEquals(emptyList(), got.toList())
    }

    @Test
    fun aDragOfWordsIsNotAFileAndLightsNothing() = page {
        over(0.2, 0.5, "")
        assertEquals(emptySet(), lit())
        assertEquals(emptyList(), dropped(0.2, 0.5, ""))
    }

    @Test
    fun everyFileOfADropGoesToOneSurface() = page {
        assertEquals(setOf<Pair<String, String?>>("b" to "x.txt", "b" to "y.txt", "b" to "z.txt"), dropped(0.8, 0.5, "x.txt,y.txt,z.txt").toSet())
    }

    @Test
    fun besideEverySurfaceADropIsTheFocusedOnesAndItSaysSo() = page {
        for (focus in listOf("a", "b")) {
            focused = focus
            pause(50)
            for ((x, y) in listOf(0.5 to 0.5, 0.02 to 0.02, -1.0 to 0.5)) {
                assertEquals("taken copy", over(x, y))
                assertEquals(setOf(focus), lit(), "$x,$y")
                assertEquals(listOf<Pair<String, String?>>(focus to "x.txt"), dropped(x, y), "$x,$y")
            }
        }
    }

    @Test
    fun aCoveredSurfaceRefusesADropAndDoesNotPassItOn() = page {
        covered = setOf("b")
        pause(50)
        assertEquals("taken none", over(0.8, 0.5))
        assertEquals(emptySet(), lit())
        assertEquals(emptyList(), dropped(0.8, 0.5))
        assertEquals(listOf<Pair<String, String?>>("a" to "x.txt"), dropped(0.2, 0.5))
        covered = setOf("a", "b")
        pause(50)
        for ((x, y) in listOf(0.2 to 0.5, 0.8 to 0.5, 0.5 to 0.5, -1.0 to 0.5)) {
            assertEquals("taken none", over(x, y))
            assertEquals(emptyList(), dropped(x, y), "$x,$y")
        }
        assertEquals("a", focused, "a drop nothing took moved the focus")
    }

    @Test
    fun aSurfaceThatTakesNoFileRefusesADropAndDoesNotPassItOn() = page {
        takes = setOf("a")
        pause(50)
        assertEquals("taken none", over(0.8, 0.5))
        assertEquals(emptyList(), dropped(0.8, 0.5))
        assertEquals("a", focused)
    }

    @Test
    fun aSurfaceThatHasGoneIsNoLongerDroppedOn() = page {
        mounted = false
        pause(100)
        assertTrue(over(0.2, 0.5).startsWith("taken"), "the browser was left to open the file over Kampr")
        assertEquals(emptyList(), dropped(0.2, 0.5))
        assertFalse(areas.values.any { it.over })
    }
}
