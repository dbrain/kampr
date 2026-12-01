package dev.kampr.shared.model

import dev.kampr.shared.wire.Block

// The newest words of a conversation, in one line: what is being written now, or else the end of the
// last turn that says anything.
fun PaneState.lastLine(): String? = live?.text?.let(::endOf) ?: turns.asReversed().firstNotNullOfOrNull { turn ->
    turn.blocks.asReversed().firstNotNullOfOrNull { block ->
        when (block) {
            is Block.Md -> endOf(block.text)
            is Block.Tool -> listOfNotNull(block.name, block.summary).joinToString(" · ")
            else -> null
        }
    }
}

private fun endOf(text: String): String? = text.lineSequence().map { it.trim() }.lastOrNull { it.isNotEmpty() }
