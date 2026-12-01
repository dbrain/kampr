package dev.kampr.mosaic

import androidx.compose.ui.input.pointer.PointerIcon

// Across moves a divider left and right; the other moves it up and down.
internal expect fun resizeCursor(across: Boolean): PointerIcon
