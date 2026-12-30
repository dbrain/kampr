package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Placeable
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import dev.kampr.shared.theme.Kampr

// The one line over a pane, on its own screen and in the wall.
val PANE_LINE: Dp = 32.dp

private val GAP = 6.dp

// A place cut shorter than this says nothing.
private val LEAST_PLACE = 48.dp

// The most of the line a long name may hold against what is said beside it.
private const val NAME_SHARE = 0.6f

// Something a pane's line says after its name. Drawn there while it fits and listed under the
// overflow when it does not, so nothing is only ever in the half that ran out of room.
class LineExtra(
    val words: String,
    // Null for what is not a state of anything, so an overflow never wears its colour.
    val tone: Color? = null,
    val draw: @Composable () -> Unit,
    val rows: @Composable ColumnScope.(close: () -> Unit) -> Unit = {
        KText(words, Kampr.tokens.type.caption, tone ?: Kampr.tokens.color.dim, Modifier.padding(horizontal = 20.dp, vertical = 8.dp), maxLines = 3)
    },
    // Offered elsewhere too, so it takes only room nothing else wants and is left out without it.
    val spare: Boolean = false,
)

// Everything on the line but the controls, which stand outside it: whatever arrives or leaves here,
// they stay where they were. `extras` go from the right, the first against the controls, so one
// arriving moves none before it, and what does not fit is behind a count at their left.
@Composable
fun LineRoom(
    offered: List<LineExtra>,
    modifier: Modifier = Modifier,
    place: (@Composable () -> Unit)? = null,
    name: @Composable () -> Unit,
) {
    val (spares, extras) = offered.partition { it.spare }
    SubcomposeLayout(modifier) { constraints ->
        val gap = GAP.roundToPx()
        val height = constraints.maxHeight
        // Unbounded, so one that does not fit is counted rather than cut to fit.
        val loose = Constraints(maxHeight = height)

        // Measured apart from what is shown, and silent: a screen reader hears a node that was
        // composed and never placed.
        fun widthOf(slot: Any, content: @Composable () -> Unit) = subcompose(slot) { Box(Modifier.clearAndSetSemantics {}) { content() } }.single().measure(loose).width
        val widths = extras.mapIndexed { index, extra -> widthOf("width-$index", extra.draw) }
        val called = subcompose("name") { Box { name() } }.single()
        val least = minOf(called.maxIntrinsicWidth(height), (constraints.maxWidth * NAME_SHARE).toInt())
        val room = (constraints.maxWidth - least).coerceAtLeast(0)

        fun fitting(within: Int): List<Int> {
            var left = within
            return widths.indices.filter { at -> (widths[at] + gap <= left).also { if (it) left -= widths[at] + gap } }
        }
        var shown = fitting(room)
        if (shown.size < extras.size) shown = fitting(room - widthOf("width-more") { MoreExtras(extras) } - gap)
        val drawn = shown.map { at -> subcompose("extra-$at") { Box { extras[at].draw() } }.single().measure(loose) }
        val hidden = extras.filterIndexed { at, _ -> at !in shown }
        val more = if (hidden.isEmpty()) null else subcompose("more") { MoreExtras(hidden) }.single().measure(loose)
        val kept = drawn.sumOf { it.width + gap } + (more?.let { it.width + gap } ?: 0)
        var spareRoom = room - kept
        val spared = spares.indices.filter { at ->
            val wants = widthOf("spare-width-$at", spares[at].draw) + gap
            (wants <= spareRoom).also { if (it) spareRoom -= wants }
        }.map { at -> subcompose("spare-$at") { Box { spares[at].draw() } }.single().measure(loose) }
        val taken = kept + spared.sumOf { it.width + gap }
        val named = called.measure(Constraints(maxWidth = (constraints.maxWidth - taken).coerceAtLeast(0), maxHeight = height))
        val rest = constraints.maxWidth - taken - named.width - gap * 2
        val placed = place?.takeIf { rest >= LEAST_PLACE.roundToPx() }
            ?.let { subcompose("place") { Box { it() } }.single().measure(Constraints(maxWidth = rest, maxHeight = height)) }
        layout(constraints.maxWidth, height) {
            fun Placeable.at(x: Int) = place(x, (height - this.height) / 2)
            named.at(0)
            placed?.at(named.width + gap)
            var x = constraints.maxWidth
            for (extra in drawn) {
                x -= extra.width + gap
                extra.at(x)
            }
            more?.let {
                x -= it.width + gap
                it.at(x)
            }
            for (extra in spared) {
                x -= extra.width + gap
                extra.at(x)
            }
        }
    }
}

@Composable
private fun MoreExtras(hidden: List<LineExtra>) {
    val tokens = Kampr.tokens
    val tone = hidden.firstNotNullOfOrNull { it.tone }
    LineMore(hidden, "+${hidden.size}", tone ?: tokens.color.dim, warns = tone != null && tone != tokens.color.dim)
}

// The press that lists what the line had no room for: a menu under a pointer, a sheet under a thumb.
@Composable
fun LineMore(hidden: List<LineExtra>, text: String, tone: Color, warns: Boolean = false, thumb: Boolean = false) {
    val tokens = Kampr.tokens
    var open by remember { mutableStateOf(false) }
    val close = { open = false }
    Box {
        Box(
            Modifier
                .action("More about this pane: ${hidden.joinToString(", ") { it.words }}", { open = true }, RoundedCornerShape(tokens.radii.pill))
                .then(if (thumb) Modifier.defaultMinSize(36.dp, 40.dp) else Modifier),
            contentAlignment = Alignment.Center,
        ) {
            StatusBadge(text, tone, tokens.color.surface, icon = KamprIcons.warning.takeIf { warns }, outlined = true)
            Hint(hidden.joinToString(" · ") { it.words })
        }
        if (open) LineMenu("More about this pane", close, thumb) { for (extra in hidden) extra.rows(this, close) }
    }
}

// What a control on the line opens: hung under it for a pointer, up from the bottom for a thumb.
@Composable
fun LineMenu(title: String, close: () -> Unit, thumb: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val scrolled: @Composable ColumnScope.() -> Unit = { Column(Modifier.verticalScroll(rememberScrollState()), content = content) }
    if (thumb) {
        Popup(popupPositionProvider = WholeWindow, onDismissRequest = close, properties = PopupProperties(focusable = true)) {
            BottomSheet(Breakpoint.Portrait, close) {
                SheetHeader(title, null, null, close, dismiss = "Close the menu")
                Column(Modifier.padding(bottom = 12.dp), content = scrolled)
            }
        }
        return
    }
    val below = with(LocalDensity.current) { PANE_LINE.roundToPx() }
    Popup(Alignment.TopEnd, IntOffset(0, below), onDismissRequest = close, properties = PopupProperties(focusable = true)) {
        MenuPanel(content = scrolled)
    }
}

// One of the joined controls at the end of a pane's line. It paints its own ground, which is what
// leaves the seam between two of them.
@Composable
fun LineButton(
    icon: Icon,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    selected: Boolean? = null,
    tint: Color? = null,
    width: Dp = 34.dp,
    height: Dp = PANE_LINE,
) {
    val tokens = Kampr.tokens
    Box(
        modifier
            .size(width, height)
            .background(tokens.picked(selected == true))
            .action(label, onClick, role = if (selected == null) Role.Button else Role.Tab, selected = selected),
        contentAlignment = Alignment.Center,
    ) {
        IconGlyph(icon, 15.dp, tint ?: if (selected == true) tokens.color.text else tokens.color.dim)
        Hint(label)
    }
}

@Composable
fun ViewButtons(views: List<PaneView>, shown: PaneView, onView: (PaneView) -> Unit, width: Dp = 34.dp, height: Dp = PANE_LINE) {
    for (view in views) {
        val icon = when (view) {
            PaneView.Terminal -> KamprIcons.shell
            PaneView.Conversation -> KamprIcons.chat
            PaneView.Split -> KamprIcons.split
        }
        LineButton(icon, "${view.name} view", { onView(view) }, selected = view == shown, width = width, height = height)
    }
}

@Composable
fun NewButton(paneId: String, width: Dp = 34.dp, height: Dp = PANE_LINE) {
    val manage = LocalManage.current
    if (!manage.enabled) return
    LineButton(KamprIcons.plus, "Start something new from this pane", { manage.openNew(paneId) }, tint = Kampr.tokens.color.accent, width = width, height = height)
}

@Composable
fun ActionsButton(paneId: String, width: Dp = 34.dp, height: Dp = PANE_LINE) {
    val manage = LocalManage.current
    if (!manage.enabled) return
    LineButton(KamprIcons.ellipsis, "Show pane actions", { manage.openActions(paneId) }, width = width, height = height)
}
