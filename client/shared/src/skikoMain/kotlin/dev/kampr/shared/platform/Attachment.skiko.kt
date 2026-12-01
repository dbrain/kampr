package dev.kampr.shared.platform

import androidx.compose.ui.graphics.ImageBitmap

actual fun decodeSampled(bytes: ByteArray, px: Int): ImageBitmap? = decodeImage(bytes)
