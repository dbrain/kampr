package dev.kampr.desktop

import org.freedesktop.dbus.annotations.DBusInterfaceName
import org.freedesktop.dbus.annotations.DBusMemberName
import org.freedesktop.dbus.interfaces.DBusInterface
import org.freedesktop.dbus.messages.DBusSignal
import org.freedesktop.dbus.types.UInt32
import org.freedesktop.dbus.types.Variant

const val NOTIFICATIONS = "org.freedesktop.Notifications"
const val NOTIFICATIONS_PATH = "/org/freedesktop/Notifications"

@DBusInterfaceName(NOTIFICATIONS)
interface Notifications : DBusInterface {
    // Not `notify`: dbus-java's proxy takes that name for Object's own and never sends it.
    @Suppress("LongParameterList")
    @DBusMemberName("Notify")
    fun post(
        app: String,
        replaces: UInt32,
        icon: String,
        summary: String,
        body: String,
        actions: List<String>,
        hints: Map<String, Variant<*>>,
        timeout: Int,
    ): UInt32

    @DBusMemberName("CloseNotification")
    fun close(id: UInt32)

    @DBusMemberName("GetCapabilities")
    fun capabilities(): List<String>

    class ActionInvoked(path: String, val id: UInt32, val action: String) : DBusSignal(path, id, action)

    class NotificationClosed(path: String, val id: UInt32, val reason: UInt32) : DBusSignal(path, id, reason)

    // KDE's own addition: what was typed into an `inline-reply` action.
    class NotificationReplied(path: String, val id: UInt32, val text: String) : DBusSignal(path, id, text)
}
