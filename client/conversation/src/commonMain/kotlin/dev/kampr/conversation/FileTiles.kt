package dev.kampr.conversation

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AttachedFile
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.named
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

private val TILE = 72.dp
private val SHORT_TILE = 48.dp
private val NARROWEST = 60.dp
private val FILE_TILE = 132.dp
private val OVERHANG = 12.dp
private val CROSS = 20.dp
private val CROSS_TOUCH = 48.dp
private const val TILE_PX = 256

// Each one is a full decode on the way to being small on every platform that cannot sample.
private val decodes = Semaphore(2)

// The files a reply holds, above its words and in the order it names them.
@Composable
internal fun FileTiles(files: List<AttachedFile>, onOpen: (PendingFile) -> Unit, onRemove: (AttachedFile) -> Unit) {
    if (files.isEmpty()) return
    val tokens = Kampr.tokens
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val still = LocalReduceMotion.current
    val tile = if (LocalTouch.current < TOUCH) SHORT_TILE else TILE
    suspend fun show(at: Int) = if (still) list.scrollToItem(at) else list.animateScrollToItem(at)
    var held by remember { mutableIntStateOf(files.size) }
    LaunchedEffect(files.size) {
        if (files.size > held) {
            // Scrolled before it is measured with them, the list is still one that ends short of the new ones.
            snapshotFlow { list.layoutInfo.totalItemsCount }.first { it == files.size }
            show(files.lastIndex)
        }
        held = files.size
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Box(Modifier.fillMaxWidth().padding(end = 4.dp), contentAlignment = Alignment.BottomEnd) {
            // Room for the count is kept whether or not it shows, so its coming and going never
            // changes whether the row scrolls.
            LazyRow(
                Modifier.fillMaxWidth().padding(start = FIELD_INSET_X).height(tile + OVERHANG),
                list,
                PaddingValues(end = TOUCH),
            ) {
                itemsIndexed(files, key = { _, it -> it.file.id }) { at, it ->
                    FileTile(it, "${at + 1} of ${files.size}", tile, onOpen, onRemove)
                }
            }
            if (list.canScrollForward || list.canScrollBackward) {
                val on = list.canScrollForward
                Column(
                    Modifier.width(TOUCH).height(tile).background(tokens.color.surface).action(
                        "${files.size} files, show the ${if (on) "last" else "first"}",
                        { scope.launch { show(if (on) files.lastIndex else 0) } },
                    ),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    KText(files.size.toString(), tokens.type.micro, tokens.color.text, maxLines = 1)
                    IconGlyph(if (on) ConversationIcons.next else ConversationIcons.previous, 14.dp, tokens.color.dim)
                }
            }
        }
        for (file in files) {
            val refused = file.file.state as? PendingFile.State.Refused ?: continue
            val words = "${file.file.name}: ${refused.reason}"
            KText(words, tokens.type.micro, tokens.color.blocked, Modifier.padding(horizontal = FIELD_INSET_X).announce(words), maxLines = 3)
        }
    }
}

// The cross hangs over the tile's corner, so a press as wide as a finger leaves most of the tile to
// open it by.
@Composable
private fun FileTile(
    attached: AttachedFile,
    place: String,
    side: Dp,
    onOpen: (PendingFile) -> Unit,
    onRemove: (AttachedFile) -> Unit,
) {
    val tokens = Kampr.tokens
    val file = attached.file
    val state = file.state
    val shape = RoundedCornerShape(tokens.radii.md)
    val thumb by produceState<ImageBitmap?>(null, file.id, file.bytes) {
        if (file.picture && file.bytes.isNotEmpty()) value = withContext(Dispatchers.Default) { decodes.withPermit { decodeThumbnail(file.bytes, TILE_PX) } }
    }
    val width = if (file.picture) maxOf(side, NARROWEST) else FILE_TILE
    val rim = if (state is PendingFile.State.Refused) tokens.color.blocked else tokens.color.line
    val face = when (state) {
        is PendingFile.State.Ready, is PendingFile.State.Placed -> Modifier.action("Open ${file.name}", { onOpen(file) }, shape, enabled = file.bytes.isNotEmpty(), state = place)
        PendingFile.State.Sending -> Modifier.named("Sending ${file.name}")
        is PendingFile.State.Refused -> Modifier.named("${file.name} was refused")
    }
    Box(Modifier.size(width + OVERHANG + 4.dp, side + OVERHANG)) {
        Box(
            Modifier.align(Alignment.BottomStart).size(width, side).then(face).clip(shape).background(tokens.color.raise).edge(BorderSpec(1.dp, rim), shape),
        ) {
            when (val image = thumb) {
                null -> FileFace(file, if (side < TILE) 1 else 2)
                else -> Image(image, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            }
            val said = when (state) {
                PendingFile.State.Sending -> "sending" to tokens.color.working
                is PendingFile.State.Refused -> "failed" to tokens.color.blocked
                else -> null
            }
            attached.label?.let { label ->
                KText(
                    tagOf(label),
                    tokens.type.micro,
                    tokens.color.accent,
                    Modifier.align(Alignment.TopStart).padding(3.dp).background(tokens.color.bg, RoundedCornerShape(tokens.radii.sm)).padding(horizontal = 4.dp),
                    maxLines = 1,
                )
            }
            said?.let { (words, tone) ->
                Box(
                    Modifier.align(Alignment.BottomStart).fillMaxWidth().background(tokens.color.bg).padding(horizontal = 6.dp, vertical = 2.dp),
                ) {
                    KText(words, tokens.type.micro, tone, maxLines = 1)
                }
            }
        }
        Box(
            Modifier.align(Alignment.TopEnd).size(CROSS_TOUCH).action("Remove ${file.name}", { onRemove(attached) }, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier.size(CROSS).background(tokens.color.surface, CircleShape).edge(BorderSpec(1.dp, tokens.color.line), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                IconGlyph(ConversationIcons.close, 10.dp, tokens.color.text)
            }
        }
    }
}

@Composable
private fun FileFace(file: PendingFile, lines: Int) {
    val tokens = Kampr.tokens
    if (file.picture) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { IconGlyph(ConversationIcons.image, 20.dp, tokens.color.dim) }
        return
    }
    Column(Modifier.fillMaxSize().padding(start = 10.dp, end = 10.dp, top = 8.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
            IconGlyph(ConversationIcons.file, 13.dp, tokens.color.dim)
            KText(typeOf(file.name), tokens.type.micro, tokens.color.dim, Modifier.width(60.dp), maxLines = 1)
        }
        KText(file.name, tokens.type.micro, tokens.color.text, maxLines = lines)
    }
}

private fun typeOf(name: String): String = name.substringAfterLast('.', "").takeIf { it.length in 1..5 }?.uppercase() ?: "FILE"
