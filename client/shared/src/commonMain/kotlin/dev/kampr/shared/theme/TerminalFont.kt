package dev.kampr.shared.theme

import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf

enum class TerminalFont(val key: String, val title: String) {
    JetBrainsMono("jetbrains", "JetBrains Mono"),
    Hack("hack", "Hack"),
}

fun terminalFontOf(key: String?): TerminalFont = TerminalFont.entries.firstOrNull { it.key == key } ?: TerminalFont.JetBrainsMono

// Inherited by a nested KamprTheme, so the theme preview cards do not fetch a face nobody picked.
val LocalTerminalFont: ProvidableCompositionLocal<TerminalFont> = staticCompositionLocalOf { TerminalFont.JetBrainsMono }
