package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import dev.kampr.shared.theme.CodeFont
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.LocalCodeFont
import dev.kampr.shared.theme.Palette
import dev.kampr.shared.theme.code

@Composable
internal fun CodeFontPicker(onPick: (CodeFont) -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val sample = remember(tokens) {
        FontSample(snippet(tokens.color), tokens.code(tokens.type.caption).copy(color = tokens.color.text, fontWeight = FontWeight.W400), tokens.color.surface2)
    }
    val titleOf = { font: CodeFont -> font.family?.title ?: "Theme (${tokens.spec.mono.title})" }
    FontPicker("code", CodeFont.entries, LocalCodeFont.current, titleOf, sample, modifier, onPick)
}

private fun snippet(color: Palette): AnnotatedString = buildAnnotatedString {
    fun ink(tone: Color, text: String) = withStyle(SpanStyle(color = tone)) { append(text) }
    ink(color.mute, "// 0O 1lI {}[]\n")
    ink(color.accent, "fn ")
    append("pick(n: u8) -> &str {\n    ")
    ink(color.accent, "if ")
    append("n != ")
    ink(color.accentHi, "0")
    append(" { ")
    ink(color.done, "\"some\"")
    append(" }\n}\n")
    ink(color.blocked, "-  0 => a == b,\n")
    ink(color.done, "+  _ => a >= b,")
}
