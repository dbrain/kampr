package dev.kampr.shared

import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import java.awt.image.BufferedImage
import java.io.ByteArrayOutputStream
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

internal fun solidPng(width: Int, height: Int, rgb: Int = 0xFF0000): ByteArray {
    val image = BufferedImage(width, height, BufferedImage.TYPE_INT_RGB)
    for (y in 0 until height) for (x in 0 until width) image.setRGB(x, y, rgb)
    val out = ByteArrayOutputStream()
    ImageIO.write(image, "png", out)
    return out.toByteArray()
}

private fun reset(pane: PaneState) = pane.applyReset(ServerMsg.GridReset(pane.id, 20, 4, emptyList(), Cursor(), emptyList()))

// docs/32: a picture is fetched once per id, and an id the node does not have is not asked about
// again until the pane's next grid.reset, however many frames draw its cells meanwhile.
class PanePicturesTest {
    private val pane = PaneState("n/p", StyleTable())
    private val asked = mutableListOf<Int>()

    private fun serving(answer: suspend (Int) -> AttachmentBytes, block: suspend () -> Unit) = runBlocking {
        val server = launch {
            pane.pictures.serve {
                asked += it
                answer(it)
            }
        }
        try {
            withTimeout(5_000) { block() }
        } finally {
            server.cancel()
        }
    }

    private suspend fun landed(from: Int) {
        while (pane.pictures.revision == from) delay(1)
    }

    @Test
    fun aPictureIsFetchedOnceAndKeepsTheBoxTheNodeNamed() = serving({ AttachmentBytes.Ok(solidPng(136, 128), "image/png", "17x8") }) {
        repeat(3) { assertNull(pane.pictures.picture(7_763_368), "nothing to draw before it lands") }
        landed(0)
        val picture = assertNotNull(pane.pictures.picture(7_763_368))
        assertEquals(17 to 8, picture.cols to picture.rows)
        assertEquals(136, picture.image.width)
        assertEquals(listOf(7_763_368), asked)
    }

    @Test
    fun aMissingPictureIsNotAskedForAgainUntilTheNextReset() = serving({ AttachmentBytes.Failed("gone", missing = true) }) {
        assertNull(pane.pictures.picture(9))
        landed(0)
        repeat(3) { assertNull(pane.pictures.picture(9)) }
        delay(20)
        assertEquals(listOf(9), asked, "asked again before a reset")
        reset(pane)
        assertNull(pane.pictures.picture(9))
        landed(1)
        assertEquals(listOf(9, 9), asked, "a reset did not ask again")
    }

    // The node's nominal cell is 16x32 px (docs/32), which is the shape a box with no header had.
    @Test
    fun aPictureWithNoBoxTakesTheNodesNominalCell() = serving({ AttachmentBytes.Ok(solidPng(20, 20), "image/png") }) {
        pane.pictures.picture(3)
        landed(0)
        val picture = assertNotNull(pane.pictures.picture(3))
        assertEquals(2 to 1, picture.cols to picture.rows)
    }

    // A pane that leaves the screen mid-fetch leaves its picture to be asked for again, rather than
    // marked as on its way for ever.
    @Test
    fun aFetchCutShortIsAskedForAgain() = runBlocking {
        val never = CompletableDeferred<AttachmentBytes>()
        val first: Job = launch {
            pane.pictures.serve {
                asked += it
                never.await()
            }
        }
        pane.pictures.picture(4)
        withTimeout(5_000) { while (asked.isEmpty()) delay(1) }
        first.cancel()
        first.join()
        val second = launch {
            pane.pictures.serve {
                asked += it
                AttachmentBytes.Ok(solidPng(8, 16), "image/png", "1x1")
            }
        }
        try {
            withTimeout(5_000) {
                while (pane.pictures.picture(4) == null) delay(1)
            }
            assertEquals(listOf(4, 4), asked)
        } finally {
            second.cancel()
        }
    }
}
