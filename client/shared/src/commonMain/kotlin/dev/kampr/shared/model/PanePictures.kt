package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.platform.decodeImage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withContext

class Picture(val image: ImageBitmap, val cols: Int, val rows: Int)

// The node's nominal cell (docs/32), the only shape a box the node did not name can be given.
private const val NOMINAL_CELL_WIDTH = 16
private const val NOMINAL_CELL_HEIGHT = 32
private const val MOST_PICTURES_HELD = 64

// The pictures a pane's placeholder cells name (docs/32). Asked for from the draw, which cannot
// fetch, so an unknown id is queued and whoever serves the pane fetches it. Every outcome is
// kept, a failure included, until the pane's next grid.reset: a frame that redraws a box whose
// picture the node does not have must not ask again.
@Stable
class PanePictures {
    private val known = LinkedHashMap<Int, Picture?>()
    private val asked = HashSet<Int>()
    private val wanted = Channel<Int>(Channel.UNLIMITED)

    var revision by mutableIntStateOf(0)
        private set

    fun picture(image: Int): Picture? {
        if (known.containsKey(image)) return known[image]
        if (asked.add(image)) wanted.trySend(image)
        return null
    }

    fun forgetMissing() {
        known.entries.removeAll { it.value == null }
    }

    suspend fun serve(fetch: suspend (image: Int) -> AttachmentBytes) {
        for (image in wanted) {
            val landed = try {
                pictureOf(fetch(image))
            } catch (cancelled: CancellationException) {
                asked.remove(image)
                throw cancelled
            }
            asked.remove(image)
            known[image] = landed
            while (known.size > MOST_PICTURES_HELD) known.remove(known.keys.first())
            revision++
        }
    }
}

private suspend fun pictureOf(got: AttachmentBytes): Picture? {
    if (got !is AttachmentBytes.Ok) return null
    val image = withContext(Dispatchers.Default) { decodeImage(got.bytes) } ?: return null
    val box = got.cells?.split('x')?.mapNotNull { it.trim().toIntOrNull() }?.takeIf { it.size == 2 && it.all { n -> n > 0 } }
    val cols = box?.get(0) ?: ((image.width + NOMINAL_CELL_WIDTH - 1) / NOMINAL_CELL_WIDTH)
    val rows = box?.get(1) ?: ((image.height + NOMINAL_CELL_HEIGHT - 1) / NOMINAL_CELL_HEIGHT)
    return Picture(image, cols, rows)
}
