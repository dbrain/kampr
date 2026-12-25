package dev.kampr.mosaic

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.PaneGone
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.WatchPresence
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.serves
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.platform.LocalDropArea
import dev.kampr.shared.platform.dropArea
import dev.kampr.shared.platform.rememberDropArea
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.ActionsButton
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.GlyphAction
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.Joined
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LineButton
import dev.kampr.shared.ui.LineExtra
import dev.kampr.shared.ui.LineMark
import dev.kampr.shared.ui.LineMenu
import dev.kampr.shared.ui.LineRoom
import dev.kampr.shared.ui.LocalMosaicCell
import dev.kampr.shared.ui.LocalPaneChrome
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.MenuRow
import dev.kampr.shared.ui.PANE_LINE
import dev.kampr.shared.ui.PaneChrome
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.PaneManageAction
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.ProgramsSheet
import dev.kampr.shared.ui.StatusMark
import dev.kampr.shared.ui.StreamNotice
import dev.kampr.shared.ui.Surface
import dev.kampr.shared.ui.ViewButtons
import dev.kampr.shared.ui.WatchNotice
import dev.kampr.shared.ui.WatchersTag
import dev.kampr.shared.ui.WholeWindow
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.asHeading
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.paneActions
import dev.kampr.shared.ui.paneExtras
import dev.kampr.shared.ui.portExtra
import dev.kampr.shared.ui.progressEdge
import dev.kampr.shared.ui.readingOrder
import dev.kampr.shared.ui.rememberWatchPresence
import dev.kampr.shared.ui.statusColor
import dev.kampr.shared.ui.statusWord
import dev.kampr.shared.util.formatLatency
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.talks

val CELL_HEADER = PANE_LINE
private val FOCUS_EDGE = 2.dp

// A peer this slow reads differently from a local pane whether or not you look at the number,
// which is the whole point of putting the number in the cell.
private const val SLOW_MS = 150.0

private fun cellStatusWord(status: AgentStatus): String? = if (status == AgentStatus.Unknown) null else statusWord(status).uppercase()

// Input reaches exactly one cell. Refusing it the way a read-only device is refused it means the
// key row and the destructive-command guard both follow the focus without knowing about it.
internal class CellIo(private val base: PaneIo, private val writable: Boolean, private val onView: (PaneView) -> Unit = {}) : PaneIo by base {
    override val readOnly: Boolean get() = !writable || base.readOnly
    override fun show(view: PaneView) = onView(view)
}

@Composable
private fun latencyTone(node: NodeInfo?): Color {
    val color = Kampr.tokens.color
    val rtt = node?.rttMs
    return when {
        node == null || !node.isServing -> color.blocked
        rtt == null -> color.mute
        rtt >= SLOW_MS -> color.working
        node.kind == "local" -> color.mute
        else -> color.dim
    }
}

private fun status(info: PaneInfo?): AgentStatus = info?.let(::statusOf) ?: AgentStatus.Unknown

fun cellPlace(info: PaneInfo?, node: NodeInfo?, pane: PaneState): String {
    val where = node?.let { "${it.host} / ${it.session}" } ?: info?.nodeId ?: "—"
    // A pane nobody has watched has no measured width, and the node omits `cols` rather than
    // reporting the layout rect, which is a width no row was ever wrapped at.
    val size = info?.let { "${it.cols?.toString() ?: "—"}×${it.rows}" }
        ?: "${pane.cells.cols}×${pane.cells.rows}"
    return "$where · $size"
}

@Composable
fun MosaicCell(
    pane: PaneState,
    info: PaneInfo?,
    node: NodeInfo?,
    focused: Boolean,
    surfaces: PaneSurfaces,
    onFocus: () -> Unit,
    onRemove: () -> Unit,
    modifier: Modifier = Modifier,
    gone: PaneGone? = null,
    header: Dp = CELL_HEADER,
    drag: MosaicDrag? = null,
    place: String = "",
    onDrop: (String) -> Unit = {},
    onMove: (Int) -> Unit = {},
    moving: () -> Boolean = { false },
    view: PaneView = PaneView.Terminal,
    onView: (PaneView) -> Unit = {},
    menu: (@Composable ColumnScope.(close: () -> Unit) -> Unit)? = null,
) {
    val tokens = Kampr.tokens
    val base = LocalPaneIo.current
    val shows by rememberUpdatedState(onView)
    val io = remember(base, focused) { CellIo(base, focused) { shows(it) } }
    val shown = when {
        !info.paints -> PaneView.Conversation
        info.talks && view == PaneView.Conversation -> PaneView.Conversation
        else -> PaneView.Terminal
    }
    var programsOpen by remember(pane.id) { mutableStateOf(false) }
    val offline = node != null && !node.serves(info)
    val held = drag?.held == pane.id
    val presence = rememberWatchPresence(pane.id, info)
    val dropped = rememberDropArea(onFocus)

    val edge = when {
        held -> tokens.color.accentHi
        focused -> tokens.color.accent
        else -> null
    }

    DisposableEffect(drag, pane.id) { onDispose { drag?.forget(pane.id) } }

    Box(
        modifier
            // The surface is taller and wider than the cell by design, and a graphicsLayer does
            // not clip: without this a cell paints over its neighbour and over the chrome.
            .clipToBounds()
            // Right-click only, which is all `paneActions` is: a long press inside a cell is the
            // grid's, exactly as it is on the pane screen, and the header carries the touch
            // affordance. The cell claims no `onLongClick` of its own, which is the opt-out.
            .paneActions(pane.id)
            .dropArea(dropped)
            // A drag needs to know where the cells actually landed, and only the layout does.
            .onGloballyPositioned {
                val rect = it.boundsInWindow()
                drag?.place(pane.id, rect.left, rect.top, rect.right, rect.bottom)
            }
            .background(tokens.color.surface2)
            // The focus is the top edge of the cell and nothing round it, so a wall is all panes.
            .drawWithContent {
                drawContent()
                if (edge != null) drawRect(edge, size = Size(size.width, FOCUS_EDGE.toPx()))
            }
            // Initial pass, unconsumed: focus follows the touch that the terminal underneath is
            // also entitled to act on.
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        awaitPointerEvent(PointerEventPass.Initial).changes
                            .firstOrNull { it.pressed }
                            ?.let { onFocus() }
                    }
                }
            },
    ) {
        CompositionLocalProvider(
            LocalPaneIo provides io,
            LocalPaneChrome provides PaneChrome(header),
            LocalMosaicCell provides true,
            LocalDropArea provides dropped,
        ) {
            Box(Modifier.fillMaxSize().heldSize(moving)) {
                if (shown == PaneView.Terminal) {
                    surfaces.Terminal(pane, info, Modifier.fillMaxSize())
                } else {
                    surfaces.Conversation(pane, info, Modifier.fillMaxSize().padding(top = header))
                }
            }
        }

        // Under the header, not over it: the cell is unreachable, its controls are not.
        if (offline) {
            CellUnavailable(node.name, node.detail ?: "${node.name} is not connected")
        } else {
            // A node can be online and still unable to stream — the socket answers and the
            // binary that carries the screens does not. A blank cell is the same lie here as it
            // is on the pane screen, and the wording it needs is the one the node already sent.
            streamFault(pane, info)?.let { CellNoStream(it) }
        }

        CellHeader(
            pane, info, node, paneExtras(pane, info, base.readOnly, gone, shown) { programsOpen = true }, presence, focused, shown, onView, onRemove, menu, drag, place, onDrop, onMove,
            Modifier.align(Alignment.TopStart).height(header),
        )

        // Four cells announcing at once is four interruptions for one fact, so only the cell that
        // input actually reaches puts the notice up. The others carry it in their header.
        if (focused) {
            WatchNotice(
                presence,
                Modifier.align(Alignment.TopEnd).padding(top = header + 6.dp, end = 10.dp),
            )
        }
    }
    if (programsOpen) {
        Popup(popupPositionProvider = WholeWindow, onDismissRequest = { programsOpen = false }, properties = PopupProperties(focusable = true)) {
            ProgramsSheet(info?.let(::paneTitle) ?: pane.id.substringAfter('/'), info?.program.orEmpty(), Breakpoint.Desktop) { programsOpen = false }
        }
    }
}

// A cell this narrow keeps its name and folds the view switch into the wall's own menu.
private val ROOM_FOR_VIEWS = 400.dp

@Composable
private fun CellHeader(
    pane: PaneState,
    info: PaneInfo?,
    node: NodeInfo?,
    extras: List<LineExtra>,
    presence: WatchPresence,
    focused: Boolean,
    shown: PaneView,
    onView: (PaneView) -> Unit,
    onRemove: () -> Unit,
    menu: (@Composable ColumnScope.(close: () -> Unit) -> Unit)?,
    drag: MosaicDrag?,
    place: String,
    onDrop: (String) -> Unit,
    onMove: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    // Never the whole id. A pane that has left the herd took its name with it, and a node ULID in
    // the slot the name was in reads as the mosaic having lost its place rather than as the shell
    // having finished. The badge beside it is what says which.
    val title = info?.let(::paneTitle) ?: pane.id.substringAfter('/')
    val latency = node?.rttMs?.let { rtt ->
        val tone = latencyTone(node)
        LineExtra(formatLatency(rtt), draw = { KText(formatLatency(rtt), tokens.type.meta, tone) })
    }
    BoxWithConstraints(
        modifier
            .fillMaxWidth()
            .background(if (focused) tokens.color.surface else tokens.color.bar)
            .progressEdge(info?.programProgress, tokens.color.working)
            .readingOrder(-1f),
    ) {
        val roomy = maxWidth >= ROOM_FOR_VIEWS
        val views = if (info.talks && info.paints) listOf(PaneView.Terminal, PaneView.Conversation) else emptyList()
        Row(Modifier.fillMaxSize().padding(start = 13.dp), verticalAlignment = Alignment.CenterVertically) {
            LineRoom(
                listOfNotNull(portExtra(info)) + extras + listOfNotNull(latency),
                Modifier.weight(1f).fillMaxHeight(),
                place = { KText(cellPlace(info, node, pane), tokens.type.captionSmall, tokens.color.mute) },
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
                    // The name is the handle, never the surface: dragging the grid itself would be
                    // the same gesture as panning it, and the pan is what a terminal is for.
                    DragHandle(title, place, drag, pane.id, onDrop, onMove, Modifier.weight(1f, fill = false)) {
                        LineMark(info)
                        KText(title, tokens.type.cardTitle, if (focused) tokens.color.text else tokens.color.dim, Modifier.weight(1f, fill = false).asHeading())
                    }
                    WatchersTag(presence.others, standalone = true)
                }
            }
            // On the focused cell alone, and against its edge: one press anywhere in a cell is what
            // gives it the focus, and a wall of four sets of buttons is mostly buttons.
            if (focused) {
                Joined(radius = 0.dp) {
                    if (roomy) ViewButtons(views, shown, onView)
                    val folded = views.filter { !roomy && it != shown }
                    if (menu != null || folded.isNotEmpty()) {
                        WallButton { close ->
                            for (view in folded) {
                                MenuRow("Show the ${view.name.lowercase()}", {
                                    close()
                                    onView(view)
                                }, if (view == PaneView.Terminal) KamprIcons.shell else KamprIcons.chat)
                            }
                            menu?.invoke(this, close)
                        }
                    }
                    ActionsButton(pane.id)
                    LineButton(KamprIcons.cross, "Remove $title from the mosaic", onRemove)
                }
            }
        }
    }
}

@Composable
private fun WallButton(rows: @Composable ColumnScope.(close: () -> Unit) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        LineButton(KamprIcons.mosaic, WALL, { open = true })
        if (open) LineMenu(WALL, { open = false }) { rows { open = false } }
    }
}

internal const val WALL = "The wall's own controls"

// Why this pane will never paint, when there is no grid on its surface to read instead.
private fun streamFault(pane: PaneState, info: PaneInfo?): String? = info?.detail?.takeUnless { pane.painted || !info.paints }

// The same words the pane screen shows, over the same wash the offline cell uses. One notice, two
// placements: a cell that phrased this itself would be a second copy of the one thing on this
// surface an operator has to act on.
@Composable
private fun CellNoStream(detail: String) {
    val tokens = Kampr.tokens
    Box(
        Modifier.fillMaxSize().background(tokens.color.bg.copy(alpha = UNAVAILABLE_WASH)),
        contentAlignment = Alignment.Center,
    ) {
        StreamNotice(detail, Modifier.padding(horizontal = 14.dp))
    }
}

// The mesh already degrades one node without touching the others; a cell says so in the node's
// own words and clears itself when the node comes back.
@Composable
private fun CellUnavailable(name: String, detail: String) {
    val tokens = Kampr.tokens
    Box(
        Modifier
            .fillMaxSize()
            .background(tokens.color.bg.copy(alpha = UNAVAILABLE_WASH))
            .announce("$name is unavailable. $detail. It recovers on its own."),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            Modifier.padding(horizontal = 18.dp),
            background = tokens.color.blockedBg,
            radius = tokens.radii.md,
            border = BorderSpec(1.dp, tokens.color.blocked),
        ) {
            Column(
                Modifier.padding(horizontal = 16.dp, vertical = 13.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                KText("Unavailable", tokens.type.bodyStrong, tokens.color.blocked)
                KText(detail, tokens.type.caption, tokens.color.dim, maxLines = 3)
                KText("recovers on its own", tokens.type.micro, tokens.color.mute)
            }
        }
    }
}

// Three ways in, because a drag is one and the readers this mosaic also has to serve reach none of
// it: a pointer drags it, Tab-and-arrows moves it, and a screen reader lists the two moves.
@Composable
private fun DragHandle(
    title: String,
    place: String,
    drag: MosaicDrag?,
    paneId: String,
    onDrop: (String) -> Unit,
    onMove: (Int) -> Unit,
    modifier: Modifier,
    content: @Composable RowScope.() -> Unit,
) {
    val tokens = Kampr.tokens
    var origin by remember(paneId) { mutableStateOf(Offset.Zero) }
    var focused by remember { mutableStateOf(false) }
    Row(
        modifier
            .height(CELL_HEADER)
            .then(if (focused) Modifier.border(2.dp, tokens.color.accentHi) else Modifier)
            .onGloballyPositioned { origin = it.positionInWindow() }
            .semantics(mergeDescendants = true) {
                contentDescription = "Reorder $title"
                role = Role.Button
                if (place.isNotEmpty()) stateDescription = place
                customActions = listOf(
                    CustomAccessibilityAction("Move this pane earlier") {
                        onMove(-1)
                        true
                    },
                    CustomAccessibilityAction("Move this pane later") {
                        onMove(1)
                        true
                    },
                )
            }
            .onFocusChanged { focused = it.isFocused }
            .focusable()
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                val delta = when (event.key) {
                    Key.DirectionLeft, Key.DirectionUp -> -1
                    Key.DirectionRight, Key.DirectionDown -> 1
                    else -> return@onPreviewKeyEvent false
                }
                onMove(delta)
                true
            }
            .pointerInput(paneId, drag) {
                if (drag == null) return@pointerInput
                detectDragGestures(
                    onDragStart = { drag.start(paneId) },
                    onDragEnd = { drag.end() },
                    onDragCancel = { drag.end() },
                ) { change, _ ->
                    change.consume()
                    val point = origin + change.position
                    drag.drag(point.x, point.y)?.let { if (it != paneId) onDrop(it) }
                }
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        content = content,
    )
}

private const val UNAVAILABLE_WASH = 0.78f
