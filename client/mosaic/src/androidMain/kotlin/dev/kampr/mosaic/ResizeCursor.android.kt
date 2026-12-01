package dev.kampr.mosaic

import androidx.compose.ui.input.pointer.PointerIcon
import android.view.PointerIcon as Pointer

internal actual fun resizeCursor(across: Boolean): PointerIcon = PointerIcon(if (across) Pointer.TYPE_HORIZONTAL_DOUBLE_ARROW else Pointer.TYPE_VERTICAL_DOUBLE_ARROW)
