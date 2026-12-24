package dev.kampr.desktop

import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.Shown
import java.awt.AWTException
import java.awt.MenuItem
import java.awt.PopupMenu
import java.awt.SystemTray
import java.awt.TrayIcon
import javax.imageio.ImageIO

// The icon the app lives behind once its window is closed, and on macOS and Windows what its
// notifications come from.
class DesktopTray(private val raise: () -> Unit, private val quit: () -> Unit) : AutoCloseable {
    private var icon: TrayIcon? = null

    // False where the desktop has no tray, or would not take the icon.
    fun appear(): Boolean {
        if (icon != null) return true
        if (!SystemTray.isSupported()) return false
        val image = DesktopTray::class.java.getResourceAsStream("/kampr-tray.png").use(ImageIO::read)
        val menu = PopupMenu().apply {
            add(MenuItem("Open Kampr").apply { addActionListener { raise() } })
            add(MenuItem("Quit").apply { addActionListener { quit() } })
        }
        val made = TrayIcon(image, "Kampr", menu).apply {
            isImageAutoSize = true
            addActionListener { raise() }
        }
        return try {
            SystemTray.getSystemTray().add(made)
            icon = made
            true
        } catch (_: AWTException) {
            false
        }
    }

    fun say(title: String, body: String) {
        if (appear()) icon?.displayMessage(title, body, TrayIcon.MessageType.NONE)
    }

    override fun close() {
        icon?.let { SystemTray.getSystemTray().remove(it) }
        icon = null
    }
}

// The tray's own balloon has no buttons and no way to take one down: a click opens the app, on
// what the newest one was about.
class TrayShade(private val tray: DesktopTray, private val focused: () -> Boolean) : Shade {
    @Volatile
    private var newest: Pair<String, Shown>? = null

    override val takesWords = false
    override val trays = true
    override val inFront: Boolean get() = focused()

    override fun show(slot: String, shown: Shown) {
        newest = slot to shown
        if (shown.sounds) tray.say(shown.title, shown.body)
    }

    override fun close(slot: String) {
        if (newest?.first == slot) newest = null
    }

    fun opened() {
        val shown = newest?.second ?: return
        newest = null
        shown.onOpen()
    }
}
