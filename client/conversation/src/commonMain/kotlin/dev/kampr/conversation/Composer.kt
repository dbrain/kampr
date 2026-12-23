package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.md.markdownKept
import dev.kampr.shared.model.BoxEdit
import dev.kampr.shared.model.ComposerMirror
import dev.kampr.shared.model.DeskLine
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.model.attachedIn
import dev.kampr.shared.model.keepTokensWhole
import dev.kampr.shared.model.labelsOf
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.platform.acceptsPastedFiles
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Answering
import dev.kampr.shared.ui.CommandHook
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LateAlt
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.TOUCH
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.readingOrder
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest

// Android hangs a text selection handle 25 dp below the line it grips, and hangs the start handle
// the same distance to the left of the character the selection begins at. They are windows of
// their own, so nothing here can clip them or move them — the only thing this bar can do is not
// stand where they land. It did not: the strip under the field came to 26 dp and the strip beside
// it to 28, each of them the sum of a padding chosen for the field's shape and one chosen for the
// bar's, and on a rotated pane — the one posture where the keys are directly under the composer —
// that cleared the handle by a single dp. The handle is the floor of both paddings now, so
// retuning either of them for how it looks cannot put a handle under the keys.
private val SELECTION_HANDLE = 25.dp
internal val FIELD_INSET_X = 16.dp
private val FIELD_INSET_Y = 12.dp

// How often a line the desk typed while the box's own keys were still coming back is looked at
// again. See `ComposerMirror.QUIET`.
private const val SETTLE_EVERY = 250L

private const val STOP_AFTER_SEND = 1000L
private val CARD_INSET = 12.dp

// A plain multi-line text box on purpose: the native keyboard's own dictation button then works,
// which no custom input surface can offer.
@Composable
fun Composer(
    agent: String?,
    enabled: Boolean,
    onSend: (String) -> Unit,
    modifier: Modifier = Modifier,
    onAttach: (() -> Unit)? = null,
    files: List<PendingFile> = emptyList(),
    onOpenFile: (PendingFile) -> Unit = {},
    onRemoveFile: (PendingFile) -> Unit = {},
    draft: String = "",
    onDraft: (String) -> Unit = {},
    desk: DeskLine? = null,
    onTakeOver: (DeskLine) -> Unit = {},
    answering: Answering = Answering.Ready,
    mirror: ComposerMirror? = null,
    mirroring: Boolean = false,
    onKeys: (List<String>) -> Unit = {},
    onCaret: (Int) -> Unit = {},
    edits: List<BoxEdit> = emptyList(),
    onEdit: (BoxEdit) -> Unit = {},
    onLabelGone: (String) -> Unit = {},
    // Offered only where the source declared `send_now` and a turn is running: the line goes in
    // now, steering the running turn, rather than waiting for it. The box clears itself, the
    // same way a send does, because the words have gone.
    onSendNow: ((String) -> Unit)? = null,
    // What a send does while a turn runs, which the button says: one that says "send" while it
    // queues is the label lying about what it does.
    midTurn: MidTurn? = null,
    tools: ComposerTools? = null,
    onTool: (String?) -> Unit = {},
    onUsage: () -> Unit = {},
    onStop: (() -> Unit)? = null,
    // Asked by an up arrow in an empty box; false where nothing sent can be had back.
    onTakeBack: () -> Boolean = { false },
    takesFiles: Boolean = true,
    activity: @Composable () -> Unit = {},
) {
    val tokens = Kampr.tokens
    // The last bar on the pane whenever the conversation is showing, and the pane is the one screen
    // the scaffold does not pad — so in landscape, where no tab bar sits under it, the reply box was
    // the thing the gesture handle landed on and the send button the thing a rotated navigation bar
    // covered. Zero on a portrait phone, where the tabs below already hold the edge.
    val safe = LocalSafeArea.current
    // **Seeded from the pane, not owned here.** A `remember` of its own died with the composable,
    // and switching to the terminal view is exactly what takes this out of the composition — so a
    // half-written reply was lost to a glance at the pane it was about. The caret goes to the end,
    // which is where somebody returning to their own sentence wants it.
    //
    // A plain `remember` and **not** `rememberTextFieldState`, whose store is `rememberSaveable`:
    // this composable is not keyed by pane, so a saved buffer restored into it is the previous
    // pane's half-written reply appearing in this one's box.
    val value = remember { TextFieldState(draft, TextRange(draft.length)) }
    // **Reported inside the edit, and it has to be.** The two other places to put this are both a
    // frame late — a `snapshotFlow` in a `LaunchedEffect` and a `SideEffect` on composition alike
    // — and the frame they are late by is the one where the operator switches to the terminal,
    // taking this composable and its unreported draft out of the composition. That is the loss
    // this seam exists to prevent, so the report happens where the old `onValueChange` did.
    //
    // An input transformation does not see `state.edit`, which is deliberate elsewhere
    // (`FieldTextInput`) and is why the three edits this file makes report for themselves.
    val live by rememberUpdatedState(mirroring)
    val keys by rememberUpdatedState(onKeys)

    // **Only a press moves a key into the pane.** The box's edits are typed there once it has been
    // quiet, and the desk's line is taken up only when the desk typed last — a read, which is all
    // that opening this view, switching to it or reconnecting ever does (rule 3).
    fun edited(before: String, after: String) {
        if (before != after) mirror?.edited()
    }

    // The caret goes where the pane's is, so a picture the pane drew at it leaves the caret after
    // the picture rather than at the end of the line.
    fun adopt(text: String) {
        value.edit {
            replace(0, length, text)
            placeCursorBeforeCharAt(mirror?.at?.coerceIn(0, length) ?: length)
        }
        onDraft(text)
    }

    val named = labelsOf(files, mirror)
    val labels by rememberUpdatedState(named)
    val labelGone by rememberUpdatedState(onLabelGone)

    // A file's own label is words the pane must never be typed, so a box holding one keeps them
    // until the send turns the label into what the node said to type.
    val held by rememberUpdatedState(files.mapNotNull { it.label })
    fun own(text: String) = held.any { it in text }
    fun flush() {
        val text = value.text.toString()
        if (!own(text)) mirror?.flush(text, live)?.let(keys)
    }

    fun TextFieldBuffer.settle(before: String): String {
        val tokens = mirror?.images == true
        keepTokensWhole(before, asCharSequence().toString(), labels).takeIf { tokens || labels.isNotEmpty() }?.let { (text, caret) ->
            replace(0, length, text)
            placeCursorBeforeCharAt(caret)
        }
        markdownKept(before, asCharSequence().toString(), selection.max)?.let { (text, caret) ->
            replace(0, length, text)
            placeCursorBeforeCharAt(caret)
        }
        val after = asCharSequence().toString()
        labels.filter { it in before && it !in after }.forEach(labelGone)
        return after
    }
    val report = remember(onDraft, mirror) {
        InputTransformation {
            val before = originalText.toString()
            val after = settle(before)
            onDraft(after)
            edited(before, after)
        }
    }

    fun rewrite(change: TextFieldBuffer.() -> Unit) {
        val before = value.text.toString()
        value.edit {
            change()
            settle(before)
        }
        onDraft(value.text.toString())
        edited(before, value.text.toString())
    }
    val ink = rememberReplyInk(named)
    val scroll = rememberScrollState()
    var laid by remember { mutableStateOf<(() -> TextLayoutResult?)?>(null) }
    // Outside edits are the box's own, never keys for the pane: a label stands for a file the
    // reply carries, and the box stops being the pane's line while it holds one.
    val edit by rememberUpdatedState(onEdit)
    LaunchedEffect(value) {
        // Drained whole rather than one a wake: an edit taken off the queue here is a write this
        // flow is not told about until a later frame, so a second one queued with it would wait.
        snapshotFlow { edits.toList() }.collect { queued ->
            if (queued.isEmpty()) return@collect
            for (next in queued) {
                val before = value.text.toString()
                value.edit { applyBoxEdit(next) }
                if (next is BoxEdit.Whole) labels.filter { it in before && it !in value.text }.forEach(labelGone)
                edit(next)
            }
            onDraft(value.text.toString())
        }
    }
    val caretTo by rememberUpdatedState(onCaret)
    LaunchedEffect(value) {
        snapshotFlow { value.selection.max }.collect { caretTo(it) }
    }
    LaunchedEffect(mirror, desk) {
        val text = value.text.toString()
        mirror?.heard(desk, text, own = own(text))?.let(::adopt)
    }
    LaunchedEffect(mirror) {
        if (mirror == null) return@LaunchedEffect
        snapshotFlow { mirror.waiting }.collectLatest {
            while (mirror.waiting) {
                delay(SETTLE_EVERY)
                val text = value.text.toString()
                mirror.settled(text, own = own(text))?.let(::adopt)
            }
        }
    }
    LaunchedEffect(mirror) {
        if (mirror == null) return@LaunchedEffect
        snapshotFlow { value.text.toString() to live }.collectLatest {
            delay(ComposerMirror.SYNC_AFTER)
            flush()
        }
    }
    // Put away before it went quiet (a look at the terminal, another pane), the box still types
    // what it holds, so the terminal shows it.
    DisposableEffect(mirror) {
        onDispose { flush() }
    }
    val typed = value.text.toString()
    val shown = remember(typed, named) { ShownReply(typed, named) }
    // A fixed radius and not `pill`, which is 999 dp and therefore always half the height of
    // whatever it is put on. That reads as a chip on one line of reply and as an oval by four,
    // which is the shape this box spends most of its life in. The send button beside it keeps the
    // pill, because a circle is what it is meant to be at any size.
    val field = RoundedCornerShape(tokens.radii.lg)

    // A file still on its way has no path yet, so a reply sent now would go without it.
    fun sendable(text: CharSequence) = enabled &&
        answering.enabled &&
        (text.isNotBlank() || files.any { it.state is PendingFile.State.Ready }) &&
        files.none { it.state == PendingFile.State.Sending }
    val ready = sendable(typed)
    val hard = LocalHardKeyboard.current
    val replyFocus = remember { FocusRequester() }
    CommandHook("reply.focus", enabled) { replyFocus.requestFocus() }
    // A soft keyboard would rise over the transcript somebody opened to read, and an unfocused
    // mosaic cell is not enabled, so only the pane being typed at takes the keys.
    LaunchedEffect(enabled, hard) {
        if (enabled && hard) {
            val _ = runCatching { replyFocus.requestFocus() }
        }
    }
    val lateAlt = remember { LateAlt() }
    // Stop takes the send's place the moment the box empties, so a second tap meant for the send
    // would land on it.
    var sends by remember { mutableIntStateOf(0) }
    var settling by remember { mutableStateOf(false) }
    LaunchedEffect(sends) {
        if (sends > 0) {
            delay(STOP_AFTER_SEND)
            settling = false
        }
    }
    fun settle() {
        sends++
        settling = true
    }

    // Read as it is sent: the words may have come in with the return behind them, undrawn as yet.
    fun send(through: (String) -> Unit) {
        val text = value.text.toString()
        if (!sendable(text)) return
        settle()
        through(text.trimEnd())
        value.clearText()
        onDraft("")
    }

    fun submit() = send(onSend)

    // Written rather than passed through, because the field does not agree with itself about it:
    // shift and return inserts a line on its own and alt and return inserts nothing at all. Doing
    // both here is what makes the two modifiers the same key to whoever is holding one.
    fun newline() {
        rewrite {
            val at = selection.min
            replace(selection.min, selection.max, "\n")
            placeCursorBeforeCharAt(at + 1)
        }
    }

    // Return sends, and a modifier with it writes the second line — which is what every agent CLI
    // on the far end of this pane already does, and what anyone with a keyboard expects of a box
    // that has a send button beside it.
    //
    // Only where there is a keyboard to press. On a phone the soft keyboard's return **is** the
    // only newline it offers, so taking it would leave a reply that can never have two lines, and
    // the send button is already on the screen an inch away. `LocalHardKeyboard` reads false on
    // every platform that cannot tell, which is the right side to be wrong on here as well.
    //
    // Both halves of the press are consumed, not just the down that acts. Nothing here is measured
    // to break without it — a key this function has taken over is simply not one to hand back half
    // of, and which half of a return a text field acts on is a platform's business, not this one's.
    fun onReturn(event: KeyEvent): Boolean {
        val alt = lateAlt.meant(event)
        if (!hard) return false
        if (event.key != Key.Enter && event.key != Key.NumPadEnter) return false
        if (event.isCtrlPressed || event.isMetaPressed) return false
        if (event.type == KeyEventType.KeyDown) {
            if (event.isShiftPressed || alt) newline() else submit()
        }
        return true
    }

    // The shell's line editing, in the box that writes to a shell's neighbour — `ReplyKeys` is
    // where the keys and the ranges are. Written through `state.edit` like the other two edits
    // here, which the input transformation does not see, so the draft is reported by hand.
    //
    // Not gated on `LocalHardKeyboard`: a soft keyboard has no ctrl to press, so there is no
    // posture to take the chord away from — and an Android phone with a keyboard attached gets
    // the same box a desk does.
    fun lineEditing(event: KeyEvent): Boolean {
        val key = lineKeyFor(event) ?: return false
        if (event.type == KeyEventType.KeyDown) {
            val edit = lineEdit(key, value.text, value.selection.min, value.selection.max)
            rewrite {
                if (edit.to > edit.from) replace(edit.from, edit.to, "")
                placeCursorBeforeCharAt(edit.from)
            }
        }
        return true
    }

    fun onUp(event: KeyEvent): Boolean {
        if (event.key != Key.DirectionUp || event.type != KeyEventType.KeyDown || value.text.isNotEmpty()) return false
        if (event.isCtrlPressed || event.isMetaPressed || event.isShiftPressed || event.isAltPressed) return false
        return enabled && onTakeBack()
    }

    // **The takeover is a press and nothing else.** Switching to this view, opening the pane or
    // reconnecting must never move a character on the far machine: looking at a pane has no side
    // effects, and a write that empties somebody's half-written sentence is the last thing to make
    // an exception of. What it does is *move* the line rather than destroy it — the words land in
    // this box before the pane is asked to let go of them — so the worst a mistimed press can cost
    // is a paste back, and the pane's own harness has an undo for it besides.
    fun takeOver(line: DeskLine) {
        value.edit {
            replace(0, 0, line.text)
            placeCursorBeforeCharAt(length)
        }
        onDraft(value.text.toString())
        onTakeOver(line)
    }

    // On the whole column rather than on the field: a `contentReceiver` on a parent serves every
    // text field under it, and it is a drag-and-drop target in its own right, so a file dropped
    // anywhere on the reply bar lands the same way a pasted one does.
    val handleRoom = (SELECTION_HANDLE - FIELD_INSET_Y).coerceAtLeast(14.dp)
    // Short of height, the settings stand beside the box rather than under it.
    val oneRow = LocalTouch.current < TOUCH
    val lead: @Composable () -> Unit = {
        if (onAttach != null && enabled) {
            GlyphTarget(
                KamprIcons.plus,
                "Attach a file for ${agent ?: "the agent"}",
                tokens.color.dim,
                onAttach,
                target = TOUCH,
                glyph = 17.dp,
            )
        }
    }
    val empty = typed.isBlank() && files.isEmpty()
    val trail: @Composable () -> Unit = {
        val whom = agent ?: "the agent"
        val sending = when (midTurn) {
            MidTurn.Queued -> "Queue this reply to $whom"
            MidTurn.Joined -> "Send this reply into the running turn of $whom"
            null -> "Send this reply to $whom"
        }
        // The name stays what the control is; *why* it will not act is its state, which is the one
        // thing a disabled button otherwise never says.
        val why = if (enabled) answering.note else null
        val stops = onStop != null && !(empty && settling)
        if (onStop != null && stops) StopButton(onStop, enabled = answering.enabled, state = why)
        if (onSendNow != null && !empty) SendNowButton({ send(onSendNow) }, ready, why)
        if (!empty || !stops) {
            SendButton(sending, if (midTurn == MidTurn.Queued && !empty) "Queue" else null, { submit() }, ready, why)
        }
    }
    // Typed while a turn runs, the toolbar is what the words can do and the model gives way to it.
    val session = tools?.session?.takeIf { empty || onStop == null }
    Column(
        modifier
            .fillMaxWidth()
            .background(tokens.color.bg)
            .then(if (takesFiles) Modifier.acceptsPastedFiles() else Modifier)
            .readingOrder(1f),
    ) {
        // Beside the box only while the two say different things: a line the box is in step with
        // is already in it, or is about to be.
        val apart = desk?.takeIf { it.text.isNotEmpty() && it.text != typed && (it.keys == null || own(typed)) }
        DeskStrip(apart, agent, enabled, { apart?.let(::takeOver) })
        Column(
            Modifier
                .fillMaxWidth()
                .absolutePadding(
                    left = CARD_INSET + safe.left,
                    top = if (oneRow) 4.dp else 6.dp,
                    right = CARD_INSET + safe.right,
                    bottom = (if (oneRow) handleRoom else 8.dp) + safe.bottom,
                )
                .background(tokens.color.surface, field)
                .edge(tokens.card.takeIf { it.visible } ?: BorderSpec(1.dp, tokens.color.line), field),
        ) {
            activity()
            FileTiles(attachedIn(typed, files, mirror), onOpenFile) { attached ->
                val token = attached.label.takeIf { attached.file.label == null }
                if (token == null) onRemoveFile(attached.file) else rewrite { cut(token) }
            }
            Row(Modifier.fillMaxWidth().padding(if (oneRow) 4.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
                if (oneRow) {
                    lead()
                    tools?.permission?.let { PermissionChip(it, onTool, Modifier.widthIn(max = 160.dp)) }
                }
                Box(
                    Modifier
                        .weight(1f)
                        .padding(
                            start = FIELD_INSET_X,
                            end = FIELD_INSET_X,
                            top = if (oneRow) 4.dp else FIELD_INSET_Y,
                            bottom = 4.dp,
                        ),
                ) {
                    val idle = when {
                        !enabled -> "read-only device"
                        else -> answering.note ?: "Reply to ${agent ?: "the agent"}…"
                    }
                    if (typed.isEmpty()) {
                        KText(
                            idle,
                            tokens.type.body,
                            if (enabled && answering.note != null) tokens.color.blocked else tokens.color.mute,
                        )
                    }
                    BasicTextField(
                        state = value,
                        enabled = enabled,
                        inputTransformation = report,
                        outputTransformation = ink,
                        onTextLayout = { laid = it },
                        scrollState = scroll,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 96.dp)
                            .quoteBars(shown, { laid?.invoke() }, { scroll.value }, tokens.color.accent)
                            .focusRequester(replyFocus)
                            .onPreviewKeyEvent { onReturn(it) || onUp(it) || lineEditing(it) }
                            .named(if (enabled) "Reply to ${agent ?: "the agent"}" else "Read-only device — replies are refused"),
                        textStyle = tokens.type.body.copy(color = tokens.color.text),
                        cursorBrush = SolidColor(tokens.color.accent),
                    )
                }
                if (oneRow) {
                    session?.let { SessionChip(it, onTool, Modifier.widthIn(max = 160.dp)) }
                    tools?.usage?.let { UsageMark(it, onUsage) }
                    trail()
                }
            }
            if (!oneRow) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    lead()
                    Row(
                        Modifier.weight(1f),
                        horizontalArrangement = if (tools?.permission == null) Arrangement.End else Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        tools?.permission?.let { PermissionChip(it, onTool, Modifier.widthIn(max = 150.dp)) }
                        session?.let { SessionChip(it, onTool, Modifier.weight(1f, fill = false)) }
                    }
                    tools?.usage?.let { UsageMark(it, onUsage) }
                    trail()
                }
            }
        }
    }
}

private fun TextFieldBuffer.cut(words: String) {
    val at = asCharSequence().indexOf(words)
    if (at >= 0) replace(at, at + words.length, "")
}

// A label goes in at the caret set apart from the words either side, and comes out with the space
// after it, so a removed file leaves the sentence as it was.
private fun TextFieldBuffer.applyBoxEdit(edit: BoxEdit) {
    val text = asCharSequence()
    when (edit) {
        is BoxEdit.Insert -> {
            val at = selection.max
            val lead = if (at > 0 && !text[at - 1].isWhitespace()) " " else ""
            val trail = if (at < length && text[at].isWhitespace()) "" else " "
            replace(at, at, lead + edit.label + trail)
            placeCursorBeforeCharAt(at + lead.length + edit.label.length + trail.length)
        }

        is BoxEdit.Remove -> {
            val at = text.indexOf(edit.label)
            if (at < 0) return
            val end = at + edit.label.length
            replace(at, if (end < length && text[end] == ' ') end + 1 else end, "")
        }

        is BoxEdit.Whole -> {
            replace(0, length, edit.text)
            placeCursorBeforeCharAt(length)
        }
    }
}
