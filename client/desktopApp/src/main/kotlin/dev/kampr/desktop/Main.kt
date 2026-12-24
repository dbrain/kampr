package dev.kampr.desktop

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.ApplicationScope
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import dev.kampr.conversation.ConversationSurfaces
import dev.kampr.mosaic.MosaicSurfaces
import dev.kampr.shared.platform.createPrefs
import dev.kampr.shared.push.DesktopShade
import dev.kampr.shared.ui.KEY_TRAY
import dev.kampr.shared.ui.KamprApp
import dev.kampr.terminal.TerminalSurfaces
import dev.kampr.terminal.bench.TerminalBenchApp
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import org.freedesktop.dbus.connections.impl.DBusConnectionBuilder
import java.awt.KeyboardFocusManager
import java.awt.SystemTray

// ConversationSurfaces wraps: it renders the transcript and delegates the terminal and the
// key row to its base, so both halves of the pane are live.
internal val surfaces = ConversationSurfaces(TerminalSurfaces())
private val mosaic = MosaicSurfaces()

fun main(args: Array<String>) {
    when (val launch = Launch.parse(args)) {
        Launch.Window -> windowed()
        is Launch.DropDown -> dropDown(launch.shown, args)
        Launch.Toggle -> if (!SingleInstance.sendToggle(SingleInstance.defaultPath())) dropDown(shown = true, args)
    }
}

private fun windowed() {
    val raises = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val quits = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    var balloons: TrayShade? = null
    val tray = DesktopTray(
        raise = {
            raises.tryEmit(Unit)
            balloons?.opened()
        },
        quit = { quits.tryEmit(Unit) },
    )
    val shade = when {
        onLinux -> busShade(trays = SystemTray.isSupported()) { raises.tryEmit(Unit) }
        SystemTray.isSupported() -> TrayShade(tray, ::focused).also { balloons = it }
        else -> null
    }
    DesktopShade.shade = shade
    try {
        application {
            KamprWindow(raises, quits, onClose = { if (createPrefs().get(KEY_TRAY) != null && tray.appear()) Closed.ToTray else Closed.ForGood })
        }
    } finally {
        tray.close()
        (shade as? AutoCloseable)?.close()
    }
}

private enum class Closed { ToTray, ForGood }

@Composable
private fun ApplicationScope.KamprWindow(raises: Flow<Unit>, quits: Flow<Unit>, onClose: () -> Closed) {
    val width = (System.getenv("KAMPR_WIDTH")?.toIntOrNull() ?: 1440).dp
    val height = (System.getenv("KAMPR_HEIGHT")?.toIntOrNull() ?: 900).dp
    val bench = System.getenv("KAMPR_BENCH") != null
    var visible by remember { mutableStateOf(true) }
    val state = rememberWindowState(width = width, height = height)
    LaunchedEffect(Unit) { quits.collect { exitApplication() } }
    Window(
        onCloseRequest = {
            when (onClose()) {
                Closed.ToTray -> visible = false
                Closed.ForGood -> exitApplication()
            }
        },
        visible = visible,
        title = if (bench) "Kampr terminal bench" else "Kampr",
        state = state,
    ) {
        LaunchedEffect(Unit) {
            raises.collect {
                visible = true
                state.isMinimized = false
                window.toFront()
                window.requestFocus()
            }
        }
        if (bench) TerminalBenchApp() else KamprApp(surfaces, mosaic = mosaic)
    }
}

private val onLinux = System.getProperty("os.name").orEmpty().startsWith("Linux")

private fun focused() = KeyboardFocusManager.getCurrentKeyboardFocusManager().activeWindow != null

private fun busShade(trays: Boolean, raise: () -> Unit) = BusShade(trays, ::focused, raise) { DBusConnectionBuilder.forSessionBus().withShared(false).build() }

private fun dropDown(shown: Boolean, args: Array<String>) {
    val toggles = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val path = SingleInstance.defaultPath()
    val instance = SingleInstance.claim(path) { toggles.tryEmit(Unit) }
    if (instance == null) {
        if (shown) SingleInstance.sendToggle(path)
        return
    }
    var shortcut: GlobalShortcut? = null
    val raises = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val shade = if (onLinux) busShade(trays = false) { raises.tryEmit(Unit) } else null
    DesktopShade.shade = shade
    try {
        shortcut = GlobalShortcut.bind(System.getenv("KAMPR_DROPDOWN_KEY") ?: "F12") { toggles.tryEmit(Unit) }
        application {
            DropDownWindow(toggles, raises, shown, DropDownSize.from(args, System.getenv())) {
                KamprApp(surfaces, mosaic = mosaic)
            }
        }
    } finally {
        shortcut?.close()
        shade?.close()
        instance.close()
    }
}
