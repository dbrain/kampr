package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr

private val SHEET_MAX_WIDTH = 420.dp

// A 844x390 landscape viewport is wide and short, so the sheet spends the width it has rather
// than scrolling a phone-shaped column through a letterbox.
internal val SHEET_WIDE_WIDTH = 720.dp
private const val SCRIM_ALPHA = 0.72f

// The requester is refused until the sheet is placed and the focus owner is live, and how many
// frames that takes is not something a caller can know.
internal const val FOCUS_FRAMES = 8

// True while something modal is drawn over the screen. A browser terminal's offscreen input renews
// its claim on the page's one focus slot every frame, so a Compose field over it never receives the
// keys unless the pane is told to stand down.
val LocalCovered = compositionLocalOf { false }

// The scrim is the theme's own ground at partial opacity rather than a colour of its own, so it
// stays right on a black brutalist ground and on a light one.
@Composable
fun Scrim(onDismiss: () -> Unit, label: String = "Close", modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    Box(
        modifier
            .fillMaxSize()
            .background(tokens.color.bg.copy(alpha = SCRIM_ALPHA))
            .gestureAction(label, onClick = onDismiss)
            .clickable(remember { MutableInteractionSource() }, indication = null, onClick = onDismiss),
    )
}

@Composable
fun selectedEdge(): BorderSpec = BorderSpec(if (Kampr.tokens.card.visible) Kampr.tokens.card.width else Kampr.tokens.chrome.width, Kampr.tokens.color.accent)

// Escape closes it and focus moves into it on open, so the sheet is operable from a keyboard.
// What holds the reader inside it is not this composable: the screen underneath drops out of the
// semantics tree while a sheet is up (see `AppScaffold`), which is what a trap buys and this is
// how Kampr buys it without turning every sheet into a platform dialog.
// Everything modal wears this: Escape dismisses it, focus moves into it on open, and a reader
// traverses it before the screen it is covering. The screen behind stops being readable at all —
// see `behindSheet` in KamprApp — which is what a focus trap buys without a platform dialog.
@Composable
fun Modifier.modal(onDismiss: () -> Unit): Modifier {
    val focus = remember { FocusRequester() }
    // Late on purpose: the requester is refused until the sheet is placed and the focus owner is
    // live, and a sheet that never takes focus is one whose Escape goes to the screen behind.
    LaunchedEffect(focus) {
        repeat(FOCUS_FRAMES) {
            withFrameNanos { }
            if (runCatching { focus.requestFocus() }.getOrDefault(false)) return@LaunchedEffect
        }
    }
    return this
        .focusRequester(focus)
        .focusable()
        .readingOrder(-1f)
        .escapes(onDismiss)
}

@Composable
fun BottomSheet(
    breakpoint: Breakpoint,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    // A sheet whose body changes under it (tabs, a poll) holds one height rather than resizing
    // with every answer; the rest fit their content.
    height: Dp? = null,
    wideWidth: Dp = SHEET_WIDE_WIDTH,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = Kampr.tokens
    Box(modifier.fillMaxSize()) {
        Scrim(onDismiss)
        BoxWithConstraints(
            Modifier.align(if (breakpoint == Breakpoint.Portrait) Alignment.BottomCenter else Alignment.Center),
        ) {
            val wanted = when (breakpoint) {
                Breakpoint.Portrait -> SHEET_MAX_WIDTH
                Breakpoint.Landscape -> SHEET_WIDE_WIDTH
                Breakpoint.Desktop -> wideWidth
            }
            val width = if (maxWidth < wanted) maxWidth else wanted
            // The sheet is the bottom of the window, which is where the gesture handle is drawn,
            // so it stops above it rather than putting its last button underneath it.
            val safe = LocalSafeArea.current
            val room = maxHeight - safe.top - safe.bottom
            val tall = room * (if (breakpoint == Breakpoint.Portrait) 0.92f else 0.94f)
            val shape = RoundedCornerShape(tokens.radii.lg)
            // Mounted beside the screen body rather than inside it, so the sheet asks for its own
            // selection. The scrim stays outside it and keeps its tap-to-dismiss.
            CompositionLocalProvider(LocalSheetWide provides (breakpoint != Breakpoint.Portrait)) {
                SelectionContainer {
                    Column(
                        Modifier
                            .absolutePadding(
                                left = safe.left,
                                top = safe.top,
                                right = safe.right,
                                bottom = safe.bottom,
                            )
                            .width(width)
                            .let { if (height == null) it.heightIn(max = tall) else it.height(if (height < tall) height else tall) }
                            .background(tokens.color.bar, shape)
                            .modal(onDismiss)
                            .edge(tokens.chrome, shape),
                        content = content,
                    )
                }
            }
        }
    }
}

// Escape is the one key every sheet and dialog owes a keyboard user, and none of them had it.
private fun Modifier.escapes(onDismiss: () -> Unit): Modifier = onKeyEvent { event ->
    if (event.type == KeyEventType.KeyDown && event.key == Key.Escape) {
        onDismiss()
        true
    } else {
        false
    }
}

// One title size for every sheet, so a phone's sheet and a desk's dialog read as the same thing.
// A 390 dp-tall landscape viewport cannot afford two rows of chrome, so compact puts the subtitle
// beside the title rather than under it.
@Composable
fun SheetHeader(
    title: String,
    subtitle: String?,
    onBack: (() -> Unit)?,
    onClose: () -> Unit,
    compact: Boolean = false,
    // A sheet titled with a pane's name would otherwise offer "Close <pane>" twice: the dismiss
    // and the destructive command in its list.
    dismiss: String = "Close $title",
    titleStyle: TextStyle? = null,
) {
    val tokens = Kampr.tokens
    val heading = titleStyle ?: tokens.type.paneTitle
    val target = if (compact) LANDSCAPE_TOUCH else TOUCH
    Row(
        Modifier
            .fillMaxWidth()
            .padding(start = if (onBack == null) 20.dp else 8.dp, top = if (compact) 10.dp else 14.dp, end = 8.dp, bottom = if (compact) 6.dp else 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (onBack != null) BackAction("Back", onBack, target = target)
        if (compact) {
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                KText(title, heading, tokens.color.text, Modifier.weight(1f, fill = false).asHeading())
                if (subtitle != null) LabelText(subtitle, tokens.type.micro, tokens.color.mute, Modifier.weight(1f, fill = false))
            }
        } else {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                KText(title, heading, tokens.color.text, Modifier.asHeading(), maxLines = 2)
                if (subtitle != null) LabelText(subtitle, tokens.type.micro, tokens.color.mute)
            }
        }
        CloseAction(dismiss, onClose, target = target)
    }
}

@Composable
fun SheetSection(label: String, compact: Boolean = false) {
    val tokens = Kampr.tokens
    Box(Modifier.padding(start = 20.dp, top = if (compact) 10.dp else 14.dp, end = 20.dp, bottom = 6.dp)) {
        LabelText(label, tokens.type.micro, tokens.color.mute)
    }
}

// A sheet asks for its own selection, and where the line falls inside one is per element: **a
// button's caption is chrome and a card's text is content.** A chip says "rename" because that is
// what pressing it does — the word is the control, and dragging across the sheet must not splice it
// into the paste. A card says what a thing *is*: a node's name, a session's path, the detail line
// under an error. Those are the strings an operator drags across a sheet to quote, and disabling
// them here would make the sheet's real content uncopyable to fix a button's caption.
@Composable
fun SheetCard(
    icon: Icon?,
    iconTint: Color?,
    title: String,
    subtitle: String,
    subtitleMono: Boolean = false,
    selected: Boolean = false,
    compact: Boolean = false,
    onClick: (() -> Unit)? = null,
    label: String? = null,
    trailing: @Composable (() -> Unit)? = null,
) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.lg)
    Row(
        Modifier
            .fillMaxWidth()
            .background(tokens.color.surface, shape)
            .edge(if (selected) selectedEdge() else tokens.card, shape)
            .let {
                if (onClick == null) {
                    it.named(listOf(title, subtitle).joinToString(", "))
                } else {
                    it.touchable().action(label ?: "$title, $subtitle", onClick, shape, selected = selected)
                }
            }
            .padding(horizontal = 15.dp, vertical = if (compact) 9.dp else 13.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (icon != null) {
            if (compact) {
                Badge(28.dp, 14.dp, icon, iconTint ?: tokens.color.accent)
            } else {
                Badge(36.dp, 17.dp, icon, iconTint ?: tokens.color.accent)
            }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            KText(title, tokens.type.bodyStrong, tokens.color.text)
            KText(
                subtitle,
                if (subtitleMono) tokens.type.meta else tokens.type.captionSmall,
                tokens.color.mute,
                maxLines = 2,
            )
        }
        if (trailing != null) {
            trailing()
        } else if (onClick != null) {
            IconGlyph(KamprIcons.chevronRight, 13.dp, tokens.color.mute)
        }
    }
}

@Composable
fun Chip(
    text: String,
    selected: Boolean,
    onClick: () -> Unit,
    quiet: Boolean = false,
    label: String? = null,
    danger: Boolean = false,
) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    Box(
        Modifier
            .background(if (selected) tokens.color.accent else tokens.color.raise, shape)
            .edge(tokens.card, shape)
            .touchable(LANDSCAPE_TOUCH)
            .action(label ?: text, onClick, shape, selected = selected)
            .padding(horizontal = 13.dp, vertical = 7.dp),
        contentAlignment = Alignment.Center,
    ) {
        DisableSelection {
            KText(
                text,
                tokens.type.pill,
                when {
                    selected -> tokens.color.onAccent
                    danger -> tokens.color.blocked
                    quiet -> tokens.color.dim
                    else -> tokens.color.text
                },
            )
        }
    }
}
