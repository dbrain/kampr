package dev.kampr.shared.theme

import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.text.TextStyle

enum class CodeFont(val key: String, val family: FamilyId?) {
    Theme("theme", null),
    JetBrainsMono("jetbrains", FamilyId.JetBrainsMono),
    IbmPlexMono("plex", FamilyId.IbmPlexMono),
}

fun codeFontOf(key: String?): CodeFont = CodeFont.entries.firstOrNull { it.key == key } ?: CodeFont.Theme

// Inherited by a nested KamprTheme, as the terminal's is.
val LocalCodeFont: ProvidableCompositionLocal<CodeFont> = staticCompositionLocalOf { CodeFont.Theme }

// JetBrains Mono draws `=>` and `!=` as one arrow and one struck equals through contextual
// alternates, which code is read with and a diff must not be: it shows the characters that were
// typed. Unquoted, because Skia's parser reads a quoted tag as no feature at all; Android's reads both.
const val AS_TYPED = "calt 0"

fun KamprTokens.code(style: TextStyle): TextStyle = style.copy(fontFamily = fonts.code, fontFeatureSettings = null)

fun KamprTokens.typed(style: TextStyle): TextStyle = style.copy(fontFamily = fonts.code, fontFeatureSettings = AS_TYPED)
