package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.LIVE_THOUGHT
import dev.kampr.shared.model.Thought
import dev.kampr.shared.model.Thoughts
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg

// One conversation's thinking, and how its words are asked for.
class ThoughtReader(val thoughts: Thoughts, private val pane: String, private val sub: String?, private val io: PaneIo) {
    fun open(id: String) {
        if (thoughts.open(id)) io.send(ClientMsg.ConvoThink(pane, sub, id, true))
    }

    // The node goes on sending the words of a thought in progress until it is told to stop.
    fun close(id: String) {
        if (thoughts.close(id) && id == LIVE_THOUGHT) io.send(ClientMsg.ConvoThink(pane, sub, id, false))
    }
}

// Null where nothing can fetch the words, and the row then offers none.
val LocalThoughts: ProvidableCompositionLocal<ThoughtReader?> = staticCompositionLocalOf { null }

@Composable
fun rememberThoughtReader(thoughts: Thoughts?, pane: String, sub: String? = null): ThoughtReader? {
    val io = LocalPaneIo.current
    val reader = remember(thoughts, pane, sub, io) { thoughts?.let { ThoughtReader(it, pane, sub, io) } }
    DisposableEffect(reader) { onDispose { reader?.close(LIVE_THOUGHT) } }
    return reader
}

// Keeps a reader who is at the end there while an open thought grows: its words are no turn, so
// nothing else says the list got longer.
@Composable
fun FollowThought(thoughts: Thoughts?, vararg keys: Any?, toEnd: () -> Unit) {
    LaunchedEffect(thoughts, *keys) {
        snapshotFlow { thoughts?.get(LIVE_THOUGHT)?.lines?.let { it.size to it.lastOrNull()?.length } }
            .collect { if (it != null) toEnd() }
    }
}

fun thoughtWords(block: Block.Think): String {
    val verb = if (block.running) "Thinking" else "Thought"
    return if (block.tokens == 0L) verb else "$verb · ~${thoughtSize(block.tokens)} tokens"
}

// Finer than a context count, because this one is watched for movement.
private fun thoughtSize(tokens: Long): String = if (tokens in 1_000..<10_000) "${tokens / 1_000}.${tokens % 1_000 / 100}k" else compactTokens(tokens)

@Composable
fun ThoughtRow(block: Block.Think, expanded: Boolean, onToggle: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val reader = LocalThoughts.current
    val id = block.id?.takeIf { reader != null }
    val open = expanded && id != null
    val said = thoughtWords(block)
    if (id != null && reader != null) {
        LaunchedEffect(open, id, reader, reader.thoughts.opening) { if (open) reader.open(id) }
    }
    Column(modifier) {
        val words = if (open) reader?.thoughts?.get(id)?.lines.orEmpty().joinToString("\n").trim() else ""
        Row(verticalAlignment = Alignment.CenterVertically) {
            ToolLine(
                if (id == null || reader == null) {
                    Modifier.touchable(LANDSCAPE_TOUCH).named(said)
                } else {
                    Modifier.touchable(LANDSCAPE_TOUCH).action(
                        if (open) "Hide the thinking, $said" else "Show the thinking, $said",
                        {
                            if (open) reader.close(id)
                            onToggle()
                        },
                        selected = open,
                    )
                },
            ) {
                ToolGlyph(ConversationIcons.thought, if (block.running) tokens.color.working else tokens.color.dim)
                KText(said, tokens.type.caption, tokens.color.dim)
                if (id != null) FoldGlyph(open)
            }
            if (words.isNotEmpty()) DisableSelection { CopyGlyph(words, "thinking") }
        }
        if (open) ThoughtWords(reader?.thoughts?.get(id), id == LIVE_THOUGHT)
    }
}

@Composable
private fun ThoughtWords(thought: Thought?, live: Boolean) {
    val tokens = Kampr.tokens
    Column(Modifier.padding(start = 24.dp, top = 4.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        val lines = thought?.lines.orEmpty()
        val none = when {
            lines.isNotEmpty() -> null
            live -> "its words show here as they come"
            thought == null -> "fetching its words"
            else -> "its words are no longer held"
        }
        none?.let { KText(it, tokens.type.caption, tokens.color.mute) }
        for (line in lines) {
            if (line.isNotBlank()) KText(line, tokens.type.caption, tokens.color.dim, maxLines = Int.MAX_VALUE)
        }
    }
}
