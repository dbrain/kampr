package dev.kampr.mosaic

import androidx.compose.ui.input.pointer.PointerIcon

internal actual fun resizeCursor(across: Boolean): PointerIcon = PointerIcon(if (across) "col-resize" else "row-resize")
