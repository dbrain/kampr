package dev.kampr.shared.model

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.TaskEnd

// A watched task's output as this client holds it. A frame's text is a piece of a stream, cut
// anywhere, so a line left open by one is finished by the next.
class TaskOutput(val id: String) {
    val lines = mutableStateListOf<String>()
    var ended by mutableStateOf<TaskEnd?>(null)
        private set

    // The output starts before what is held: the node serves a long one from its tail.
    var cut by mutableStateOf(false)
        private set
    var refused by mutableStateOf(false)
        internal set
    private var open = false

    fun apply(msg: ServerMsg.ConvoTask) {
        refused = false
        if (msg.start) {
            lines.clear()
            open = false
            ended = null
            cut = msg.at > 0
        }
        if (msg.text.isNotEmpty()) {
            val pieces = msg.text.removeSuffix("\n").split('\n').map { it.removeSuffix("\r") }
            if (open) lines[lines.lastIndex] += pieces.first()
            lines += if (open) pieces.drop(1) else pieces
            open = !msg.text.endsWith('\n')
        }
        msg.ended?.let { ended = it }
    }
}
