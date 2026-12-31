package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Wholes
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.BlockCut
import dev.kampr.shared.wire.ClientMsg

// The rest of one conversation's cut blocks, and how it is asked for.
class WholeReader(val wholes: Wholes, private val pane: String, private val sub: String?, private val io: PaneIo) {
    fun ask(cut: BlockCut) = io.send(ClientMsg.ConvoWhole(pane, sub, cut.turn, cut.block, wholes.at(cut)))
}

// Null where nothing can fetch the rest, and what was sent is then all there is.
val LocalWholes: ProvidableCompositionLocal<WholeReader?> = staticCompositionLocalOf { null }

@Composable
fun rememberWholeReader(wholes: Wholes?, pane: String, sub: String? = null): WholeReader? {
    val io = LocalPaneIo.current
    return remember(wholes, pane, sub, io) { wholes?.let { WholeReader(it, pane, sub, io) } }
}

// Fetches the block for as long as it is on the screen, a part at a time: each is asked for once the
// one before it is here, so leaving stops it. What it says is where that has got to.
@Composable
fun fetchWhole(cut: BlockCut?): String? {
    val reader = LocalWholes.current
    if (cut == null || cut.whole || reader == null) return null
    val at = reader.wholes.at(cut)
    LaunchedEffect(cut, at, reader, reader.wholes.opening) { reader.ask(cut) }
    return when {
        reader.wholes.isLost(cut) -> "the rest of this is no longer held"
        at == 0L -> "loading ${sizeWords(cut.bytes)}"
        else -> "loading ${sizeWords(cut.bytes)} · ${at * 100 / cut.bytes}%"
    }
}

// Under a message or a block of code that was sent as far as its beginning.
@Composable
fun MoreOf(cut: BlockCut?, modifier: Modifier = Modifier) {
    val reader = LocalWholes.current
    if (cut == null || cut.whole || reader == null) return
    val tokens = Kampr.tokens
    var asked by remember(cut, reader, reader.wholes.opening) { mutableStateOf(false) }
    val lost = reader.wholes.isLost(cut)
    Row(modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        KText("${sizeWords(cut.shown ?: 0)} of ${sizeWords(cut.bytes)}", tokens.type.caption, tokens.color.mute)
        when {
            lost -> KText("the rest of this is no longer held", tokens.type.caption, tokens.color.mute)

            asked -> KText("loading", tokens.type.caption, tokens.color.mute)

            else -> KText(
                "Show more",
                tokens.type.caption,
                tokens.color.accent,
                Modifier.touchable(LANDSCAPE_TOUCH).action("Show more of this", {
                    asked = true
                    reader.ask(cut)
                }),
            )
        }
    }
}
