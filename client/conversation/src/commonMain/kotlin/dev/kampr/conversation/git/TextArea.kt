package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.named

// Words of more than one line. Enter is a newline here, and ctrl or cmd with it is the button.
@Composable
fun TextArea(hint: String, state: TextFieldState, modifier: Modifier = Modifier, lines: IntRange = 1..5, label: String = hint, onSubmit: () -> Unit = {}) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    DisableSelection {
        Box(modifier.fillMaxWidth().background(tokens.color.surface2, shape).edge(tokens.card, shape).padding(horizontal = 11.dp, vertical = 10.dp)) {
            if (state.text.isEmpty()) KText(hint, tokens.type.caption, tokens.color.mute)
            BasicTextField(
                state = state,
                lineLimits = TextFieldLineLimits.MultiLine(lines.first, lines.last),
                textStyle = tokens.type.caption.copy(color = tokens.color.text),
                cursorBrush = SolidColor(tokens.color.accent),
                modifier = Modifier.fillMaxWidth().named(label).onPreviewKeyEvent {
                    val submits = it.key == Key.Enter && (it.isCtrlPressed || it.isMetaPressed)
                    if (submits && it.type == KeyEventType.KeyDown) onSubmit()
                    submits
                },
            )
        }
    }
}
