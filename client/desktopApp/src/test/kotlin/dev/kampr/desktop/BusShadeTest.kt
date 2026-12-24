package dev.kampr.desktop

import dev.kampr.shared.push.NoticeChoice
import dev.kampr.shared.push.Shown
import org.freedesktop.dbus.connections.impl.DBusConnection
import org.freedesktop.dbus.connections.impl.DBusConnectionBuilder
import org.freedesktop.dbus.types.UInt32
import org.freedesktop.dbus.types.Variant
import java.nio.file.Files
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

private class Posted(val id: UInt32, val replaces: UInt32, val title: String, val body: String, val actions: List<String>, val hints: Map<String, Variant<*>>)

private class StubServer(private val offers: List<String>) : Notifications {
    val posted = CopyOnWriteArrayList<Posted>()
    val closed = CopyOnWriteArrayList<UInt32>()
    private val next = AtomicInteger(1)

    override fun getObjectPath() = NOTIFICATIONS_PATH
    override fun isRemote() = false
    override fun capabilities() = offers
    override fun close(id: UInt32) {
        closed += id
    }

    override fun post(app: String, replaces: UInt32, icon: String, summary: String, body: String, actions: List<String>, hints: Map<String, Variant<*>>, timeout: Int): UInt32 {
        val id = if (replaces.toInt() == 0) UInt32(next.getAndIncrement().toLong()) else replaces
        posted += Posted(id, replaces, summary, body, actions, hints)
        return id
    }
}

// A bus of the test's own, with no service files: nothing here can reach the operator's desktop.
class BusShadeTest {
    private val dir = Files.createTempDirectory("kampr-bus")
    private val address = "unix:path=${dir.resolve("bus")}"
    private val daemon: Process
    private val opened = mutableListOf<AutoCloseable>()

    init {
        val config = dir.resolve("bus.conf")
        Files.writeString(
            config,
            """
            <!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
             "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
            <busconfig><type>session</type><listen>$address</listen>
            <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
            </busconfig>
            """.trimIndent(),
        )
        daemon = ProcessBuilder("dbus-daemon", "--nofork", "--config-file=$config").inheritIO().start()
        until("the bus to listen") { Files.exists(dir.resolve("bus")) }
    }

    @AfterTest
    fun cleanup() {
        opened.asReversed().forEach { it.close() }
        daemon.destroy()
        dir.toFile().deleteRecursively()
    }

    private fun until(what: String, met: () -> Boolean) {
        val deadline = System.nanoTime() + 15_000_000_000
        while (!met()) {
            assertTrue(System.nanoTime() < deadline, "$what never happened")
            Thread.sleep(20)
        }
    }

    private fun connect(): DBusConnection = DBusConnectionBuilder.forAddress(address).withShared(false).build()

    private fun serving(vararg offers: String): Pair<StubServer, DBusConnection> {
        val server = StubServer(offers.toList())
        val connection = connect().also(opened::add)
        connection.requestBusName(NOTIFICATIONS)
        connection.exportObject(NOTIFICATIONS_PATH, server)
        return server to connection
    }

    private var raised = 0

    private fun shade() = BusShade(trays = false, focused = { false }, raise = { raised++ }, connect = ::connect).also(opened::add)

    @Test
    fun a_press_a_reply_and_an_open_each_reach_the_question_they_were_on() {
        val (server, bus) = serving("body-markup", "actions", "inline-reply")
        val shade = shade()
        until("the capabilities to be read") { shade.takesWords }
        val heard = CopyOnWriteArrayList<String>()
        val choices = listOf(NoticeChoice("1", "Apple"), NoticeChoice("2", "Pear"), NoticeChoice("3", "Type something", text = true))
        fun ask(slot: String) = shade.show(slot, Shown("claude needs you", "a < b", sounds = true, choices, { key, text -> heard += "$slot $key $text" }) { heard += "$slot open" })

        for (slot in listOf("a", "b", "c", "d")) ask(slot)
        until("all four to be shown") { server.posted.size == 4 }
        val first = server.posted.first()
        assertEquals("a &lt; b", first.body)
        assertEquals(listOf("default", "Open", "press:1", "Apple", "press:2", "Pear", "inline-reply", "Type something"), first.actions)
        assertFalse("suppress-sound" in first.hints)
        val ids = server.posted.map { it.id }

        bus.sendMessage(Notifications.ActionInvoked(NOTIFICATIONS_PATH, ids[0], "press:2"))
        until("the press") { heard.size == 1 }
        bus.sendMessage(Notifications.ActionInvoked(NOTIFICATIONS_PATH, ids[1], "inline-reply"))
        bus.sendMessage(Notifications.NotificationReplied(NOTIFICATIONS_PATH, ids[1], "a fig"))
        until("the reply") { heard.size == 2 }
        assertEquals(0, raised, "answering in place must not open the app")
        bus.sendMessage(Notifications.ActionInvoked(NOTIFICATIONS_PATH, ids[2], "default"))
        until("the open") { heard.size == 3 }
        bus.sendMessage(Notifications.ActionInvoked(NOTIFICATIONS_PATH, ids[0], "press:1"))
        bus.sendMessage(Notifications.ActionInvoked(NOTIFICATIONS_PATH, ids[3], "press:1"))
        until("the last press") { heard.size == 4 }
        assertEquals(listOf("a 2 null", "b 3 a fig", "c open", "d 1 null"), heard.toList())
        assertEquals(1, raised)
    }

    @Test
    fun an_update_replaces_quietly_and_a_question_dealt_with_elsewhere_is_taken_down() {
        val (server, bus) = serving("actions")
        val shade = shade()
        var dismissed = 0
        fun show(sounds: Boolean) = shade.show("kampr.blocked", Shown("t", "a < b", sounds, onDismiss = { dismissed++ }) {})
        show(sounds = true)
        show(sounds = false)
        until("both") { server.posted.size == 2 }
        assertEquals(server.posted[0].id, server.posted[1].replaces)
        assertEquals("a < b", server.posted[1].body, "a server with no markup is sent none")
        assertNotNull(server.posted[1].hints["suppress-sound"])
        assertFalse(shade.takesWords)

        val id = server.posted[0].id
        bus.sendMessage(Notifications.NotificationClosed(NOTIFICATIONS_PATH, id, UInt32(1)))
        shade.close("kampr.blocked")
        until("one that only timed out to be taken down") { server.closed.toList() == listOf(id) }

        show(sounds = true)
        until("the next") { server.posted.size == 3 }
        bus.sendMessage(Notifications.NotificationClosed(NOTIFICATIONS_PATH, server.posted[2].id, UInt32(2)))
        until("the dismissal") { dismissed == 1 }
    }

    @Test
    fun a_desktop_with_no_notification_service_says_so() {
        val shade = shade()
        until("the trouble") { shade.trouble != null }
    }
}
