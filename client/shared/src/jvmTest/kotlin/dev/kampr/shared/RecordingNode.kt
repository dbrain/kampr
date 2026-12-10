package dev.kampr.shared

import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

internal class Asked(val method: String, val path: String, val headers: Map<String, String>, val body: String = "")

// Answers every request with whatever `answer` says for its path, and keeps each request's line
// and headers: what a request can get wrong here is entirely in what it carried.
internal class RecordingNode(private val answer: (method: String, path: String) -> Pair<Int, String>) {
    val asked = CopyOnWriteArrayList<Asked>()
    var port: Int = 0
        private set
    private var server: ServerSocket? = null

    val base: String get() = "http://127.0.0.1:$port"

    fun start() {
        val socket = ServerSocket(0)
        port = socket.localPort
        server = socket
        thread(isDaemon = true) {
            while (!socket.isClosed) {
                val client = runCatching { socket.accept() }.getOrNull() ?: return@thread
                thread(isDaemon = true) { serve(client) }
            }
        }
    }

    fun stop() {
        server?.close()
        server = null
    }

    private fun serve(client: Socket): Unit = client.use {
        val input = it.getInputStream()
        val header = StringBuilder()
        while (!header.endsWith("\r\n\r\n")) {
            val byte = input.read()
            if (byte < 0) return
            header.append(byte.toChar())
        }
        val lines = header.lines().filter { line -> line.isNotEmpty() }
        val (method, path) = lines.first().split(' ').let { parts -> parts[0] to parts[1] }
        val headers = lines.drop(1).associate { line -> line.substringBefore(':').lowercase() to line.substringAfter(':').trim() }
        val sent = headers["content-length"]?.toIntOrNull()?.let { length -> input.readNBytes(length).decodeToString() }.orEmpty()
        asked += Asked(method, path, headers, sent)
        val (status, body) = answer(method, path)
        val bytes = body.toByteArray()
        val out = it.getOutputStream()
        out.write(
            "HTTP/1.1 $status X\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray(),
        )
        out.write(bytes)
        out.flush()
    }
}
