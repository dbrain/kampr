package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

actual fun keyPlatform(): KeyPlatform = KeyPlatform(mac = false, browser = false)

@Composable
internal actual fun Modifier.commandKeys(press: (Chord, repeat: Boolean) -> Boolean): Modifier = previewChords({ it.nativeKeyEvent.repeatCount > 0 }, press)
