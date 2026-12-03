package dev.kampr.desktop

import org.freedesktop.dbus.DBusPath
import org.freedesktop.dbus.Struct
import org.freedesktop.dbus.annotations.DBusInterfaceName
import org.freedesktop.dbus.annotations.DBusMemberName
import org.freedesktop.dbus.annotations.Position
import org.freedesktop.dbus.connections.impl.DBusConnection
import org.freedesktop.dbus.connections.impl.DBusConnectionBuilder
import org.freedesktop.dbus.interfaces.DBusInterface
import org.freedesktop.dbus.messages.DBusSignal
import org.freedesktop.dbus.types.UInt32
import org.freedesktop.dbus.types.UInt64
import org.freedesktop.dbus.types.Variant
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

private const val PORTAL = "org.freedesktop.portal.Desktop"
private const val PORTAL_PATH = "/org/freedesktop/portal/desktop"

// The portal names an app by the .desktop file install-desktop.sh writes; KDE lists the shortcut
// under that entry in System Settings, where it can be rebound.
private const val APP_ID = "kampr-desktop"
private const val SHORTCUT = "toggle"

typealias Vardict = Map<String, Variant<*>>

@DBusInterfaceName("org.freedesktop.host.portal.Registry")
interface PortalRegistry : DBusInterface {
    @DBusMemberName("Register")
    fun register(appId: String, options: Vardict)
}

@DBusInterfaceName("org.freedesktop.portal.Request")
interface PortalRequest : DBusInterface {
    class Response(path: String, val response: UInt32, val results: @JvmSuppressWildcards Vardict) : DBusSignal(path, response, results)
}

@DBusInterfaceName("org.freedesktop.portal.GlobalShortcuts")
interface GlobalShortcuts : DBusInterface {
    @DBusMemberName("CreateSession")
    fun createSession(options: Vardict): DBusPath

    @DBusMemberName("BindShortcuts")
    fun bindShortcuts(session: DBusPath, shortcuts: List<Shortcut>, parentWindow: String, options: Vardict): DBusPath

    class Activated(
        path: String,
        val session: DBusPath,
        val shortcutId: String,
        val timestamp: UInt64,
        val options: @JvmSuppressWildcards Vardict,
    ) : DBusSignal(path, session, shortcutId, timestamp, options)
}

class Shortcut(
    @field:Position(0) @JvmField val id: String,
    @field:Position(1) @JvmField val properties: @JvmSuppressWildcards Vardict,
) : Struct()

// The XDG GlobalShortcuts portal, because a Wayland compositor gives no app a key it is not
// focused for. Where there is no portal, `kampr-desktop --toggle` bound by hand does the same.
class GlobalShortcut private constructor(private val connection: DBusConnection) : AutoCloseable {
    override fun close() = connection.close()

    companion object {
        fun bind(trigger: String, onActivated: () -> Unit): GlobalShortcut? = try {
            val connection = DBusConnectionBuilder.forSessionBus().build()
            GlobalShortcut(connection).also { thread(isDaemon = true, name = "kampr-desktop-shortcut") { it.bindOn(trigger, onActivated) } }
        } catch (e: Exception) {
            System.err.println("kampr-desktop: no session bus for a global shortcut: ${e.message}")
            null
        }
    }

    private val responses = ConcurrentHashMap<String, CompletableFuture<Vardict>>()

    private fun response(path: String) = responses.computeIfAbsent(path) { CompletableFuture() }

    private fun bindOn(trigger: String, onActivated: () -> Unit) {
        try {
            connection.addSigHandler(PortalRequest.Response::class.java) { signal ->
                val future = response(signal.path)
                if (signal.response.toInt() == 0) future.complete(signal.results) else future.completeExceptionally(IllegalStateException("the portal answered ${signal.response}"))
            }
            val _ = runCatching { connection.getRemoteObject(PORTAL, PORTAL_PATH, PortalRegistry::class.java).register(APP_ID, emptyMap()) }
            val portal = connection.getRemoteObject(PORTAL, PORTAL_PATH, GlobalShortcuts::class.java)
            val session = request("session") { token -> portal.createSession(mapOf("handle_token" to Variant(token), "session_handle_token" to Variant("kampr"))) }
                .let { DBusPath(it["session_handle"]!!.value as String) }
            connection.addSigHandler(GlobalShortcuts.Activated::class.java) { if (it.session.path == session.path && it.shortcutId == SHORTCUT) onActivated() }
            val shortcut = Shortcut(SHORTCUT, mapOf("description" to Variant("Show or hide Kampr"), "preferred_trigger" to Variant(trigger)))
            request("bind") { token -> portal.bindShortcuts(session, listOf(shortcut), "", mapOf("handle_token" to Variant(token))) }
        } catch (e: Exception) {
            System.err.println("kampr-desktop: the global shortcut was not bound: ${e.message}")
        }
    }

    // The Response can arrive before the call returns its handle, so the handle is predicted from
    // the token and listened for first, as the portal documentation asks.
    private fun request(token: String, call: (String) -> DBusPath): Vardict {
        val sender = connection.uniqueName.removePrefix(":").replace('.', '_')
        val future = response("$PORTAL_PATH/request/$sender/$token")
        val _ = call(token)
        return future.get(10, TimeUnit.MINUTES)
    }
}
