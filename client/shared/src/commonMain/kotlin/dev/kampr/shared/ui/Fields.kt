package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import kotlinx.coroutines.flow.collectLatest

// `onSubmit` is what puts a labelled action key on the phone's keyboard. Without one the IME
// shows a plain Return, a single-line field swallows it, and the field has no way at all to be
// finished from the keyboard that is covering the button.
//
// It is handed the text as the key is pressed. What the caller last composed can be older: a key
// typed in the same batch of input has not been drawn yet, so a value or a verdict taken from
// composition would submit without it. The button beside a field reads it at the press too.
@Composable
fun KField(
    hint: String,
    state: TextFieldState,
    modifier: Modifier = Modifier,
    style: TextStyle = Kampr.tokens.type.meta,
    label: String? = null,
    keyboard: KeyboardOptions = KeyboardOptions.Default,
    onSubmit: ((String) -> Unit)? = null,
    onEdit: InputTransformation? = null,
    lines: TextFieldLineLimits = TextFieldLineLimits.SingleLine,
) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    Box(
        modifier
            .fillMaxWidth()
            .background(tokens.color.surface2, shape)
            .edge(tokens.card, shape)
            .padding(horizontal = 11.dp, vertical = 10.dp),
    ) {
        // A field already selects its own contents, with its own handles. A container above it
        // would draw a second selection over the same glyphs and drag the hint painted behind
        // them into the copy.
        DisableSelection {
            if (state.text.isEmpty()) KText(hint, style, tokens.color.mute)
        }
        BasicTextField(
            state = state,
            lineLimits = lines,
            textStyle = style.copy(color = tokens.color.text),
            cursorBrush = SolidColor(tokens.color.accent),
            keyboardOptions = if (onSubmit == null) keyboard else keyboard.copy(imeAction = ImeAction.Go),
            onKeyboardAction = onSubmit?.let { submit -> { submit(state.text.toString()) } },
            inputTransformation = onEdit,
            modifier = Modifier.fillMaxWidth().named(label ?: hint),
        )
    }
}

// The caret is state a caller holding a plain String does not have, so only the text comes from the
// caller here; the caret stays. A caller whose String changes underneath the field — a row removed
// from a list, leaving a different row in the same place — is still authoritative and re-seeds it,
// and one that declines an edit by keeping its own String gets that String back on screen.
@Composable
fun KField(
    hint: String,
    text: String,
    modifier: Modifier = Modifier,
    style: TextStyle = Kampr.tokens.type.meta,
    label: String? = null,
    keyboard: KeyboardOptions = KeyboardOptions.Default,
    onSubmit: ((String) -> Unit)? = null,
    lines: TextFieldLineLimits = TextFieldLineLimits.SingleLine,
    onText: (String) -> Unit,
) {
    val state = remember { TextFieldState(text) }
    val told = remember { Told(text) }
    val owned by rememberUpdatedState(text)
    val tell by rememberUpdatedState(onText)
    SideEffect {
        if (text != told.text) {
            told.text = text
            state.setTextAndPlaceCursorAtEnd(text)
        }
    }
    // Inside the edit, as the reply box reports its own: a frame later, a press in the same batch of
    // input has already acted on the text without it.
    val telling = remember {
        InputTransformation {
            val edited = asCharSequence().toString()
            if (edited != told.text) {
                told.text = edited
                tell(edited)
            }
        }
    }
    LaunchedEffect(state) {
        snapshotFlow { state.text.toString() }.collectLatest { judged ->
            // The recomposition carrying the caller's answer is in the first frame, not before it.
            repeat(2) { withFrameNanos { } }
            if (owned != judged && state.text.contentEquals(judged)) {
                told.text = owned
                state.setTextAndPlaceCursorAtEnd(owned)
            }
        }
    }
    KField(hint, state, modifier, style, label, keyboard, onSubmit, telling, lines)
}

private class Told(var text: String)

@Composable
fun OnTyped(state: TextFieldState, onText: (was: String, now: String) -> Unit) {
    val tell by rememberUpdatedState(onText)
    val seed = remember(state) { state.text.toString() }
    LaunchedEffect(state) {
        var was = seed
        snapshotFlow { state.text.toString() }.collect { now ->
            if (now != was) tell(was, now)
            was = now
        }
    }
}

@Composable
fun LabelledField(
    label: String,
    hint: String,
    state: TextFieldState,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        LabelText(label, tokens.type.micro, tokens.color.mute)
        KField(hint, state, label = label)
    }
}

// `workspace.create` and `tab.create` take an env map, which is what makes "a Claude session in
// this worktree with these variables" one call rather than a scripted sequence (findings §3.12).
@Composable
fun EnvEditor(
    rows: List<Pair<String, String>>,
    onChange: (Int, Pair<String, String>) -> Unit,
    onAdd: () -> Unit,
    onRemove: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        LabelText("Environment", tokens.type.micro, tokens.color.mute)
        rows.forEachIndexed { index, (key, value) ->
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KField("NAME", key, Modifier.weight(1f), label = "Variable name") {
                    onChange(index, rows[index].copy(first = it))
                }
                KField("value", value, Modifier.weight(1.2f), label = "Value of $key") {
                    onChange(index, rows[index].copy(second = it))
                }
                GlyphTarget(
                    KamprIcons.cross,
                    "Remove ${key.ifBlank { "this variable" }}",
                    tokens.color.mute,
                    { onRemove(index) },
                    target = LANDSCAPE_TOUCH,
                    glyph = 13.dp,
                )
            }
        }
        AddAction("Add a variable", onAdd)
    }
}

@Composable
internal fun AddAction(text: String, onAdd: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier.touchable(LANDSCAPE_TOUCH).action(text, onAdd).padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        IconGlyph(KamprIcons.plus, 12.dp, tokens.color.accent)
        DisableSelection { KText(text, tokens.type.captionSmall, tokens.color.accent) }
    }
}
