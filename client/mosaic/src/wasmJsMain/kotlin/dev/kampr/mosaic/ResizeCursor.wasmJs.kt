package dev.kampr.mosaic

import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.fromKeyword

@OptIn(ExperimentalComposeUiApi::class)
internal actual fun resizeCursor(across: Boolean): PointerIcon = PointerIcon.fromKeyword(if (across) "col-resize" else "row-resize")
