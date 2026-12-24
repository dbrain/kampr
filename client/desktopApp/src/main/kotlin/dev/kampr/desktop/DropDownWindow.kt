package dev.kampr.desktop

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.window.ApplicationScope
import androidx.compose.ui.window.Window
import kotlinx.coroutines.flow.Flow
import java.awt.GraphicsEnvironment
import java.awt.MouseInfo
import java.awt.Toolkit

@Composable
fun ApplicationScope.DropDownWindow(toggles: Flow<Unit>, raises: Flow<Unit>, startShown: Boolean, size: DropDownSize, content: @Composable () -> Unit) {
    var visible by remember { mutableStateOf(startShown) }
    Window(
        onCloseRequest = ::exitApplication,
        visible = visible,
        undecorated = true,
        alwaysOnTop = true,
        resizable = false,
        title = "Kampr",
    ) {
        LaunchedEffect(Unit) {
            toggles.collect {
                when (toggleAction(visible, window.isActive)) {
                    ToggleAction.Show -> visible = true
                    ToggleAction.Raise -> window.dropUnderPointer(size)
                    ToggleAction.Hide -> visible = false
                }
            }
        }
        LaunchedEffect(Unit) {
            raises.collect {
                visible = true
                window.dropUnderPointer(size)
            }
        }
        LaunchedEffect(visible) {
            if (visible) window.dropUnderPointer(size)
        }
        content()
    }
}

// The screen the pointer is on at each activation, so the window drops where the person is looking.
private fun java.awt.Window.dropUnderPointer(size: DropDownSize) {
    val config = MouseInfo.getPointerInfo()?.device?.defaultConfiguration
        ?: GraphicsEnvironment.getLocalGraphicsEnvironment().defaultScreenDevice.defaultConfiguration
    bounds = dropDownBounds(config.bounds, Toolkit.getDefaultToolkit().getScreenInsets(config), size)
    toFront()
    requestFocus()
}
