package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PixelMap
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.v2.runDesktopComposeUiTest
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.graphicAttachmentId
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.typography
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ColorSpec
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Style
import dev.kampr.terminal.render.Placeholders
import dev.kampr.terminal.view.TerminalMiniature
import java.awt.image.BufferedImage
import java.io.ByteArrayOutputStream
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

// What Claude Code 2.1.353 drew for an attached picture (docs/32): image 7763368 as a 17x8 box,
// every cell carrying both its row and its column.
private const val IMAGE = 7_763_368
private const val BOX_COLS = 17
private const val BOX_ROWS = 8
private const val LEFT = 2
private const val TOP = 1

private fun redPng(width: Int, height: Int): ByteArray {
    val image = BufferedImage(width, height, BufferedImage.TYPE_INT_RGB)
    for (y in 0 until height) for (x in 0 until width) image.setRGB(x, y, 0xFF0000)
    val out = ByteArrayOutputStream()
    ImageIO.write(image, "png", out)
    return out.toByteArray()
}

private class PictureNode(private val answer: AttachmentBytes) : PaneIo {
    val asked = mutableListOf<String>()
    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String) = PanePrefs()
    override suspend fun attachment(paneId: String, id: String): AttachmentBytes {
        asked += id
        return answer
    }
}

private val RED = AttachmentBytes.Ok(redPng(136, 128), "image/png", "${BOX_COLS}x${BOX_ROWS}")
private val GONE = AttachmentBytes.Failed("gone", missing = true)

private fun boxRows(): List<RowDiff> = (0 until BOX_ROWS).map { row ->
    val cells = (0 until BOX_COLS).map { marks(IMAGE, row, it) }
    val base = StringBuilder().apply { repeat(BOX_COLS) { appendCodePoint(Placeholders.BASE) } }.toString()
    RowDiff(TOP + row, listOf(Run(0, " ".repeat(LEFT)), Run(1, base, m = cells), Run(0, "after")))
}

private fun claudesPicture(rows: Int = 20): PaneState {
    val styles = StyleTable()
    val (r, g, b) = ink(IMAGE)
    styles.append(1, listOf(Style(fg = ColorSpec.Rgb(r, g, b))))
    val pane = PaneState(Phone.PANE, styles)
    pane.applyReset(ServerMsg.GridReset(Phone.PANE, 40, rows, boxRows(), Cursor(0, TOP + BOX_ROWS, true), emptyList()))
    return pane
}

private fun Color.isRed() = red > 0.8f && green < 0.2f && blue < 0.2f

private class Area(val left: Int, val top: Int, val right: Int, val bottom: Int) {
    fun count(map: PixelMap, what: (Color) -> Boolean): Int {
        var n = 0
        for (y in top until bottom) for (x in left until right) if (what(map[x, y])) n++
        return n
    }
    val area get() = (right - left) * (bottom - top)
}

@OptIn(ExperimentalTestApi::class)
class PicturesInAPaneTest {
    private fun ComposeUiTest.box(session: PaneSession): Area {
        val grid = session.grid
        return Area(
            (grid.originX + LEFT * grid.cellWidth).toInt() + 1,
            (grid.originY + TOP * grid.cellHeight).toInt() + 1,
            (grid.originX + (LEFT + BOX_COLS) * grid.cellWidth).toInt() - 1,
            (grid.originY + (TOP + BOX_ROWS) * grid.cellHeight).toInt() - 1,
        )
    }

    @Test
    fun thePictureIsDrawnInTheCellsThatPlaceIt() = runDesktopComposeUiTest(411, 914) {
        val node = PictureNode(RED)
        val session = PaneSession(Phone.PANE)
        phoneTerminal(claudesPicture(), session, io = node)
        waitUntil(timeoutMillis = 5_000) { box(session).let { it.count(onRoot().captureToImage().toPixelMap()) { c -> c.isRed() } > it.area / 3 } }
        val map = onRoot().captureToImage().toPixelMap()
        val grid = session.grid
        val after = Area(
            (grid.originX + (LEFT + BOX_COLS) * grid.cellWidth).toInt() + 1,
            (grid.originY + TOP * grid.cellHeight).toInt(),
            (grid.originX + (LEFT + BOX_COLS + 5) * grid.cellWidth).toInt(),
            (grid.originY + (TOP + BOX_ROWS) * grid.cellHeight).toInt(),
        )
        assertEquals(0, after.count(map) { it.isRed() }, "the picture spilled past its box")
        assertEquals(listOf(graphicAttachmentId(IMAGE)), node.asked.distinct())
        assertEquals(1, node.asked.size, "asked for one picture more than once")
    }

    // No picture is a blank box, never a row of private-use tofu; and a 404 is not asked again
    // until the next grid.reset however often the pane repaints.
    @Test
    fun aPictureTheNodeDoesNotHaveIsABlankBox() = runDesktopComposeUiTest(411, 914) {
        val node = PictureNode(GONE)
        val pane = claudesPicture()
        val session = PaneSession(Phone.PANE)
        phoneTerminal(pane, session, io = node)
        waitUntil(timeoutMillis = 5_000) { node.asked.isNotEmpty() }
        waitForIdle()
        val map = onRoot().captureToImage().toPixelMap()
        val box = box(session)
        val ground = map[box.left, box.top]
        assertEquals(0, box.count(map) { it != ground }, "something was drawn in a box with no picture")
        pane.applyPatch(ServerMsg.GridPatch(Phone.PANE, boxRows(), Cursor(0, TOP + BOX_ROWS, true), emptyList()))
        waitForIdle()
        assertEquals(1, node.asked.size, "a 404 was asked again before a reset")
        pane.applyReset(ServerMsg.GridReset(Phone.PANE, 40, 20, boxRows(), Cursor(0, TOP + BOX_ROWS, true), emptyList()))
        waitUntil(timeoutMillis = 5_000) { node.asked.size == 2 }
    }

    @Test
    fun aMiniatureDrawsThePictureToo() = runComposeUiTest {
        val node = PictureNode(RED)
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Monospace)
        // Short enough that a miniature shows it from the top rather than from its live end.
        val pane = claudesPicture(rows = 10)
        setContent {
            CompositionLocalProvider(
                LocalTokens provides KamprTokens(SoftTheme, fonts, typography(fonts, SoftTheme.label, TypeScale.Phone)),
                LocalPaneIo provides node,
            ) {
                Box(Modifier.size(200.dp, 120.dp).testTag("mini")) { TerminalMiniature(pane) }
            }
        }
        waitUntil(timeoutMillis = 5_000) {
            val map = onNodeWithTag("mini").captureToImage().toPixelMap()
            var red = 0
            for (y in 0 until map.height) for (x in 0 until map.width) if (map[x, y].isRed()) red++
            red > 50
        }
        assertTrue(node.asked.isNotEmpty())
    }
}
