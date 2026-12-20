package dev.kampr.shared.model

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ServerMsg

// The node's handle for the thinking in progress, whichever message it belongs to.
const val LIVE_THOUGHT = "live"

// Held by the line, so a long thought still being written reshapes only its last one.
class Thought {
    val lines = mutableStateListOf<String>()

    internal fun apply(start: Boolean, text: String) {
        if (start) lines.clear()
        if (text.isEmpty()) return
        val pieces = text.split('\n')
        if (lines.isEmpty()) {
            lines += pieces
        } else {
            lines[lines.lastIndex] += pieces.first()
            lines += pieces.drop(1)
        }
    }
}

// The words of one conversation's thinking, which the node sends only for what was opened.
class Thoughts {
    private val held = mutableStateMapOf<String, Thought>()
    private val asked = mutableSetOf<String>()

    // Moves when the node has opened the conversation again, and knows nothing of what was asked.
    var opening by mutableIntStateOf(0)
        private set

    operator fun get(id: String): Thought? = held[id]

    // Whether the node has yet to be asked.
    fun open(id: String): Boolean = asked.add(id)

    // Whether the node was still being asked.
    fun close(id: String): Boolean {
        held.remove(id)
        return asked.remove(id)
    }

    internal fun apply(msg: ServerMsg.ConvoThought) {
        if (msg.id in asked) held.getOrPut(msg.id, ::Thought).apply(msg.start, msg.text)
    }

    internal fun reopened() {
        asked.clear()
        opening++
    }

    internal fun thoughtEnded() {
        held.remove(LIVE_THOUGHT)
    }

    internal fun clear() {
        held.clear()
        asked.clear()
    }
}
