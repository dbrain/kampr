package dev.kampr.desktop

import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import dev.kampr.conversation.ConversationSurfaces
import dev.kampr.mosaic.MosaicSurfaces
import dev.kampr.shared.ui.KamprApp
import dev.kampr.terminal.TerminalSurfaces
import dev.kampr.terminal.bench.TerminalBenchApp
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow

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

private fun windowed() = application {
    val width = (System.getenv("KAMPR_WIDTH")?.toIntOrNull() ?: 1440).dp
    val height = (System.getenv("KAMPR_HEIGHT")?.toIntOrNull() ?: 900).dp
    val bench = System.getenv("KAMPR_BENCH") != null
    Window(
        onCloseRequest = ::exitApplication,
        title = if (bench) "Kampr terminal bench" else "Kampr",
        state = rememberWindowState(width = width, height = height),
    ) {
        if (bench) TerminalBenchApp() else KamprApp(surfaces, mosaic = mosaic)
    }
}

private fun dropDown(shown: Boolean, args: Array<String>) {
    val toggles = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val path = SingleInstance.defaultPath()
    val instance = SingleInstance.claim(path) { toggles.tryEmit(Unit) }
    if (instance == null) {
        if (shown) SingleInstance.sendToggle(path)
        return
    }
    var shortcut: GlobalShortcut? = null
    try {
        shortcut = GlobalShortcut.bind(System.getenv("KAMPR_DROPDOWN_KEY") ?: "F12") { toggles.tryEmit(Unit) }
        application {
            DropDownWindow(toggles, shown, DropDownSize.from(args, System.getenv())) {
                KamprApp(surfaces, mosaic = mosaic)
            }
        }
    } finally {
        shortcut?.close()
        instance.close()
    }
}
