package dev.kampr.terminal

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp
import dev.kampr.terminal.render.FONT_BOLD
import dev.kampr.terminal.render.FONT_ITALIC
import dev.kampr.terminal.render.TextCache
import org.jetbrains.skia.Bitmap
import org.jetbrains.skia.ImageInfo
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private val LIGATURES = listOf(">=", "->", "!=")
private val FONT_KEYS = listOf(0, FONT_BOLD, FONT_ITALIC, FONT_BOLD or FONT_ITALIC)

private fun painted(size: TextUnit, density: Float, paint: DrawScope.(TextCache) -> Unit): ByteArray = onSceneThread {
    val family = terminalFamily("mono")
    val scene = ImageComposeScene(width = 240, height = 80, density = Density(density)) {
        val cache = TextCache(rememberTextMeasurer(cacheSize = 0), family)
        Canvas(Modifier.fillMaxSize()) {
            cache.metrics(size)
            paint(cache)
        }
    }
    try {
        val image = scene.render()
        val bitmap = Bitmap().also { it.allocPixels(ImageInfo.makeN32Premul(image.width, image.height)) }
        check(image.readPixels(bitmap)) { "the scene rendered no pixels" }
        bitmap.readPixels()!!
    } finally {
        scene.close()
    }
}

private fun <T> measured(size: TextUnit, density: Float, read: (TextCache) -> T): T {
    var out: T? = null
    painted(size, density) { out = read(it) }
    return out!!
}

// The run the grid draws, against the same cells drawn one by one at the cell pitch. A 40 px em at
// density 1 makes the 600/1000 advance a whole 24 px, so the two can only differ by the glyphs drawn.
class TerminalLigaturesTest {
    private fun joinedAndApart(typed: String, fontKey: Int): Pair<ByteArray, ByteArray> {
        val cell = 24f
        val joined = painted(40.sp, 1f) { drawText(it.run(typed, fontKey), Color.Black, Offset.Zero) }
        val apart = painted(40.sp, 1f) { cache ->
            typed.forEachIndexed { i, c -> drawText(cache.glyph(c.code, fontKey), Color.Black, Offset(i * cell, 0f)) }
        }
        return joined to apart
    }

    @Test
    fun aRunOfPlainLettersDrawsAsItsCellsDo() {
        val (joined, apart) = joinedAndApart("ab", 0)
        assertContentEquals(apart, joined, "the comparison itself is unsound, so a difference below proves nothing")
    }

    @Test
    fun theTerminalFaceJoinsAnOperatorIntoOneLigature() {
        for (key in FONT_KEYS) {
            for (typed in LIGATURES) {
                val (joined, apart) = joinedAndApart(typed, key)
                assertFalse(joined.contentEquals(apart), "$typed in font key $key draws as its two characters")
            }
        }
    }

    // A ligature that changed the run's advance would push every cell after it off the grid. Every
    // boundary is checked, at a size whose advance is not a whole pixel.
    @Test
    fun aLigatureKeepsEveryCellAfterItOnTheGrid() {
        val line = "a >= b -> c != d <= e == f => g"
        for (key in FONT_KEYS) {
            val positions = measured(13.sp, 2.625f) { cache ->
                val advance = cache.run("M".repeat(line.length), key).let { it.getHorizontalPosition(line.length, true) / line.length }
                val run = cache.run(line, key)
                advance to (0..line.length).map { run.getHorizontalPosition(it, true) }
            }
            val (advance, at) = positions
            assertTrue(advance > 1f, "the advance has to be a real measurement")
            at.forEachIndexed { i, x ->
                assertTrue(abs(x - i * advance) < 0.01f, "font key $key: cell $i starts at $x, not ${i * advance}")
            }
        }
    }
}
