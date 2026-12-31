package dev.kampr.shared.model

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.BlockCut
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.cut

// The rest of the blocks a conversation was sent cut. What arrives goes into the turn in place of
// what was there, so whatever reads a turn reads the whole of it.
class Wholes(private val turns: MutableList<Turn>) {
    private class Patch {
        val text = StringBuilder()
        var bytes = 0L
    }

    private val patches = mutableMapOf<Pair<String, Int>, Patch>()
    private val reached = mutableStateMapOf<Pair<String, Int>, Long>()
    private val lost = mutableStateMapOf<Pair<String, Int>, Boolean>()

    // Moves when the node has opened the conversation again, and an answer to what was asked before
    // may never come.
    var opening by mutableIntStateOf(0)
        private set

    // How far into the block what has come reaches, and so what to ask for next.
    fun at(cut: BlockCut): Long = reached[cut.key] ?: cut.shown ?: 0

    fun isLost(cut: BlockCut): Boolean = cut.key in lost

    internal fun apply(msg: ServerMsg.ConvoPiece) {
        val key = msg.turn to msg.block
        val index = turns.indexOfFirst { it.id == msg.turn }
        val block = turns.getOrNull(index)?.blocks?.getOrNull(msg.block) ?: return
        val cut = block.cut?.takeUnless { it.whole } ?: return
        if (msg.gone) {
            lost[key] = true
            return
        }
        if (msg.at != at(cut)) return
        val filled = when (block) {
            is Block.Diff -> {
                val patch = patches.getOrPut(key, ::Patch)
                patch.text.append(msg.text)
                msg.next?.let {
                    reached[key] = it
                    return
                }
                block.copy(text = patch.text.toString(), cut = cut.copy(whole = true))
            }

            is Block.Md -> block.copy(text = block.text.grown(cut, msg), cut = cut.grown(msg))

            is Block.Code -> block.copy(text = block.text.grown(cut, msg), cut = cut.grown(msg))

            else -> return
        }
        forget(key)
        turns[index] = turns[index].let { turn -> turn.copy(blocks = turn.blocks.toMutableList().also { it[msg.block] = filled }) }
    }

    internal fun reopened() {
        lost.clear()
        opening++
    }

    internal fun clear() {
        patches.clear()
        reached.clear()
        lost.clear()
    }

    private fun forget(key: Pair<String, Int>) {
        patches.remove(key)
        reached.remove(key)
        lost.remove(key)
    }

    private val BlockCut.key get() = turn to block
}

// The node ends what it cut with a word on how much is left, for a client that cannot ask.
private fun String.grown(cut: BlockCut, msg: ServerMsg.ConvoPiece): String = (if (cut.grown) this else substringBeforeLast('…')) + msg.text

private fun BlockCut.grown(msg: ServerMsg.ConvoPiece): BlockCut = copy(shown = msg.next ?: bytes, whole = msg.next == null, grown = true)

// A turn sent again is cut again, and what has come of its blocks since is still theirs.
internal fun Turn.keeping(held: Turn): Turn {
    if (blocks.none { it.cut != null }) return this
    return copy(
        blocks = blocks.mapIndexed { at, block ->
            val had = held.blocks.getOrNull(at)
            val more = had?.cut?.takeIf { (it.whole || it.grown) && it.bytes == block.cut?.bytes }
            if (more != null && had::class == block::class) had else block
        },
    )
}
