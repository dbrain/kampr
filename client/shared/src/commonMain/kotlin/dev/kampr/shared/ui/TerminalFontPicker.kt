package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.sp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.LocalTerminalFont
import dev.kampr.shared.theme.TerminalFont
import dev.kampr.shared.theme.terminalPalette
import dev.kampr.shared.wire.Style

@Composable
internal fun TerminalFontPicker(onPick: (TerminalFont) -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val sample = remember(tokens) {
        val palette = tokens.terminalPalette()
        val plain = Style()
        FontSample(
            SAMPLE,
            TextStyle(fontFamily = tokens.fonts.terminal, fontSize = 13.sp, color = palette.foreground(plain)),
            palette.background(plain),
        )
    }
    FontPicker("terminal", TerminalFont.entries, LocalTerminalFont.current, { it.title }, sample, modifier, onPick)
}

private val SAMPLE: AnnotatedString = buildAnnotatedString {
    append("┌─ kampr ─────────┬─────────────┐\n")
    append("│ ❯ cargo test    │ ✓ 142 passed│\n")
    append("│ 0O 1lI {}[] =>  │ ")
    withStyle(SpanStyle(fontWeight = FontWeight.W700)) { append("bold") }
    append(" ")
    withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append("italic") }
    append(" │\n")
    append("└─────────────────┴─────────────┘")
}
