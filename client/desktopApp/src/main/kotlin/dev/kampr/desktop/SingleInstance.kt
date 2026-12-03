package dev.kampr.desktop

import java.io.IOException
import java.net.StandardProtocolFamily
import java.net.UnixDomainSocketAddress
import java.nio.ByteBuffer
import java.nio.channels.ServerSocketChannel
import java.nio.channels.SocketChannel
import java.nio.file.Files
import java.nio.file.Path
import kotlin.concurrent.thread

class SingleInstance private constructor(private val path: Path, private val server: ServerSocketChannel) : AutoCloseable {
    override fun close() {
        server.close()
        Files.deleteIfExists(path)
    }

    companion object {
        private const val TOGGLE: Byte = 't'.code.toByte()

        fun defaultPath(): Path = Path.of(System.getenv("XDG_RUNTIME_DIR") ?: System.getProperty("java.io.tmpdir"), "kampr-desktop.sock")

        // Null when another live instance already answers on [path].
        fun claim(path: Path, onToggle: () -> Unit): SingleInstance? {
            if (sendNothing(path)) return null
            Files.deleteIfExists(path)
            val server = ServerSocketChannel.open(StandardProtocolFamily.UNIX)
            try {
                server.bind(UnixDomainSocketAddress.of(path))
            } catch (e: IOException) {
                server.close()
                return null
            }
            thread(isDaemon = true, name = "kampr-desktop-instance") {
                while (server.isOpen) {
                    val peer = try {
                        server.accept()
                    } catch (e: IOException) {
                        break
                    }
                    peer.use {
                        val buffer = ByteBuffer.allocate(1)
                        if (it.read(buffer) == 1 && buffer.get(0) == TOGGLE) onToggle()
                    }
                }
            }
            return SingleInstance(path, server)
        }

        fun sendToggle(path: Path): Boolean = send(path, byteArrayOf(TOGGLE))

        private fun sendNothing(path: Path): Boolean = send(path, ByteArray(0))

        private fun send(path: Path, bytes: ByteArray): Boolean = try {
            SocketChannel.open(UnixDomainSocketAddress.of(path)).use { it.write(ByteBuffer.wrap(bytes)) }
            true
        } catch (e: IOException) {
            false
        }
    }
}
