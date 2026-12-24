package dev.kampr.desktop

import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.Shown
import org.freedesktop.dbus.connections.impl.DBusConnection
import org.freedesktop.dbus.types.UInt32
import org.freedesktop.dbus.types.Variant
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

private const val OPEN = "default"
private const val REPLY = "inline-reply"
private const val PRESS = "press:"
private const val DISMISSED = 2

// The Linux desktop's own notifications, over the session bus. Everything touching the bus runs on
// one thread, in order, so a slow notification server never holds the app.
class BusShade(
    override val trays: Boolean,
    private val focused: () -> Boolean,
    private val raise: () -> Unit,
    connect: () -> DBusConnection,
) : Shade,
    AutoCloseable {
    private class Standing(val id: UInt32, val shown: Shown)

    private val bus = Executors.newSingleThreadExecutor { Thread(it, "kampr-notifications").apply { isDaemon = true } }
    private val standing = mutableMapOf<String, Standing>()
    private var connection: DBusConnection? = null
    private var server: Notifications? = null
    private var markup = false

    @Volatile
    override var takesWords = false
        private set

    @Volatile
    override var trouble: String? = null
        private set

    override val inFront: Boolean get() = focused()

    init {
        bus.execute {
            try {
                val connection = connect().also { this.connection = it }
                val server = connection.getRemoteObject(NOTIFICATIONS, NOTIFICATIONS_PATH, Notifications::class.java)
                val capabilities = server.capabilities()
                markup = "body-markup" in capabilities
                takesWords = REPLY in capabilities
                connection.addSigHandler(Notifications.ActionInvoked::class.java) { bus.execute { invoked(it.id, it.action) } }
                connection.addSigHandler(Notifications.NotificationClosed::class.java) { bus.execute { closed(it.id, it.reason) } }
                if (takesWords) {
                    connection.addSigHandler(Notifications.NotificationReplied::class.java) { bus.execute { replied(it.id, it.text) } }
                }
                this.server = server
            } catch (e: Exception) {
                failed("This desktop has no notification service Kampr can reach.", e)
            }
        }
    }

    override fun show(slot: String, shown: Shown) = later { server ->
        val words = shown.choices.firstOrNull { it.text }
        val actions = buildList {
            add(OPEN)
            add("Open")
            for (choice in shown.choices.filterNot { it.text }) {
                add(PRESS + choice.key)
                add(choice.label)
            }
            if (words != null) {
                add(REPLY)
                add(words.label)
            }
        }
        val hints = buildMap<String, Variant<*>> {
            put("desktop-entry", Variant("kampr-desktop"))
            if (!shown.sounds) put("suppress-sound", Variant(true))
            if (words != null) put("x-kde-reply-placeholder-text", Variant(words.label))
        }
        val replaces = standing[slot]?.id ?: UInt32(0)
        val body = if (markup) escaped(shown.body) else shown.body
        val id = server.post("Kampr", replaces, "kampr", shown.title, body, actions, hints, -1)
        standing[slot] = Standing(id, shown)
    }

    override fun close(slot: String) = later { server ->
        standing.remove(slot)?.let { server.close(it.id) }
    }

    override fun close() {
        bus.execute {
            for (note in standing.values) takeDown(note.id)
            connection?.close()
        }
        bus.shutdown()
        val _ = bus.awaitTermination(1, TimeUnit.SECONDS)
    }

    private fun later(run: (Notifications) -> Unit) = bus.execute {
        val server = server ?: return@execute
        try {
            run(server)
        } catch (e: Exception) {
            failed("The desktop's notification service refused the last notification.", e)
        }
    }

    private fun failed(why: String, e: Exception) {
        trouble = why
        System.err.println("kampr-desktop: $why ${e.message}")
    }

    private fun takeDown(id: UInt32) = try {
        server?.close(id)
    } catch (_: Exception) {
        // Already gone from the desktop, which is all that was wanted.
    }

    private fun taken(id: UInt32): Shown? {
        val slot = standing.entries.firstOrNull { it.value.id == id }?.key ?: return null
        return standing.remove(slot)?.shown
    }

    private fun invoked(id: UInt32, action: String) {
        // The reply itself comes as a signal of its own.
        if (action == REPLY) return
        val shown = taken(id) ?: return
        takeDown(id)
        when {
            action.startsWith(PRESS) -> shown.onChoice(action.removePrefix(PRESS), null)

            else -> {
                raise()
                shown.onOpen()
            }
        }
    }

    private fun replied(id: UInt32, text: String) {
        val shown = taken(id) ?: return
        takeDown(id)
        shown.choices.firstOrNull { it.text }?.let { shown.onChoice(it.key, text) }
    }

    // One that timed out may still be in the desktop's history, so only a person's own dismissal
    // lets it go: the rest can still be pressed, and still has to be taken down.
    private fun closed(id: UInt32, reason: UInt32) {
        if (reason.toInt() == DISMISSED) taken(id)?.onDismiss()
    }
}

private fun escaped(text: String) = text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
