package dev.kampr.shared.model

import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.canQueue
import dev.kampr.shared.wire.canUnqueue

// A source that can take a message back is told it whole, under an id it can be named by, and
// whether it waits behind the turn in flight; it has no keys to type.
//
// Both answer whether it left: a write with no socket to go down is dropped rather than queued, and
// the pane counts it, so the count standing still is the whole of the answer.
fun PaneState.tell(text: String, id: String, queue: String? = "next".takeIf { runState == "running" && abilities.canQueue }, send: (ClientMsg) -> Unit): Boolean {
    val before = undelivered
    send(ClientMsg.InputText(this.id, text, id = id, queue = queue))
    return undelivered == before
}

private fun PaneState.say(text: String, id: String, paints: Boolean, send: (ClientMsg) -> Unit): Boolean {
    val before = undelivered
    val keys = mirror.submit(text)
    keys.forEachIndexed { at, key -> send(ClientMsg.InputText(this.id, key, id = id.takeIf { at == keys.lastIndex && paints })) }
    return undelivered == before
}

fun PaneState.put(text: String, id: String, paints: Boolean, send: (ClientMsg) -> Unit): Boolean = if (abilities.canUnqueue) tell(text, id, send = send) else say(text, id, paints, send)

fun PaneState.reply(
    text: String,
    paints: Boolean,
    now: Double,
    words: String = text,
    files: List<PendingFile> = emptyList(),
    send: (ClientMsg) -> Unit,
): Boolean {
    val id = newSendId()
    val left = put(text, id, paints, send)
    sends.sent(text, turns, facets.queued, left, now, id, words, files)
    return left
}
