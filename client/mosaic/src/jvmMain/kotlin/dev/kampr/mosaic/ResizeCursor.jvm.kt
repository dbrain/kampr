package dev.kampr.mosaic

import androidx.compose.ui.input.pointer.PointerIcon
import java.awt.Cursor

internal actual fun resizeCursor(across: Boolean): PointerIcon = PointerIcon(Cursor.getPredefinedCursor(if (across) Cursor.E_RESIZE_CURSOR else Cursor.N_RESIZE_CURSOR))
