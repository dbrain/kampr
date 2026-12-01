package dev.kampr.shared.net

import dev.kampr.shared.wire.ClientMsg
import kotlinx.coroutines.channels.Channel

// What one chunk carries, in base64 characters: what a keystroke can be made to wait behind.
internal const val PASTE_CHUNK_CHARS = 22_000

// The files on their way up one socket, each sent only as fast as the node asks for it. A browser
// buffers whatever it is handed, so the credit is what keeps a keystroke from queueing behind a
// whole file, and not the order things are sent in.
//
// One with an id is kept until the node answers it, because until then the socket going is the only
// word there will be about it. One without is never answered, so it is over with its last chunk.
internal class PasteLane {
    private class Going(val paste: ClientMsg.Paste) {
        var queued = 0
        var sent = 0
    }

    private val going = LinkedHashMap<Int, Going>()
    private var lastRid = 0

    val chunks = Channel<ClientMsg.PasteChunk>(Channel.UNLIMITED)

    fun open(paste: ClientMsg.Paste): ClientMsg.PasteOpen {
        val rid = ++lastRid
        going[rid] = Going(paste)
        return ClientMsg.PasteOpen(rid, paste.pane, paste.b64.length, paste.name, paste.typed, paste.id)
    }

    fun more(rid: Int, n: Int) {
        val file = going[rid] ?: return
        val b64 = file.paste.b64
        repeat(n) {
            val end = minOf(file.queued + PASTE_CHUNK_CHARS, b64.length)
            if (end > file.queued) chunks.trySend(ClientMsg.PasteChunk(rid, b64.substring(file.queued, end)))
            file.queued = end
        }
    }

    // The file this was the last of, once it has left.
    fun sent(chunk: ClientMsg.PasteChunk): ClientMsg.Paste? {
        val file = going[chunk.rid] ?: return null
        file.sent += chunk.b64.length
        if (file.sent < file.paste.b64.length) return null
        if (file.paste.id == null) going.remove(chunk.rid)
        return file.paste
    }

    fun answered(id: String) {
        going.values.removeAll { it.paste.id == id }
    }

    fun stop(rid: Int): ClientMsg.Paste? = going.remove(rid)?.paste

    // The files that will not arrive because the socket they were going up has gone.
    fun abandon(): List<ClientMsg.Paste> {
        val lost = going.values.map { it.paste }
        going.clear()
        while (chunks.tryReceive().isSuccess) { }
        return lost
    }
}
