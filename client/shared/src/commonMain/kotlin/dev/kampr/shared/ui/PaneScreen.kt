package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.ForwardTarget
import dev.kampr.shared.model.Heat
import dev.kampr.shared.model.PaneGone
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.WatchPresence
import dev.kampr.shared.model.homeRelative
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.platform.keyRowNeeded
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.limitsWord
import dev.kampr.shared.util.usageChip
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.talks

// What is actually rendered, against what was asked for. A remembered preference, a deep link and
// the desktop's own Split default all outlive the transcript that justified them, and the pane they
// name is still live — so the terminal is where that lands, and the request is kept rather than
// rewritten, which is what brings the operator's choice back when the transcript returns.
private fun viewOn(info: PaneInfo?, view: PaneView): PaneView = when {
    !info.paints -> PaneView.Conversation
    info.talks -> view
    else -> PaneView.Terminal
}

// A muffit session is a conversation and nothing else, so it has no other view to switch to.
private val PaneInfo?.switches: Boolean get() = talks && paints

// The room a conversation needs at its foot to be worth opening: one line of reply box, its
// padding, and the send button beside it — 70 dp, which `aReplyBoxIsNoTallerThanTheRoomReservedForIt`
// holds the composer to.
//
// **The pane header floats over the conversation and is paid for as a top padding**, so on a short
// window the two compete for the same pixels and the header, being measured first, wins all of
// them. Rotated with the keys up that left the reply box 0 dp tall (#319) — a pane you cannot type
// into, which is the defect this whole surface exists to prevent. A header you cannot read is worth
// less than a box you can type into, so the header is what yields.
val REPLY_ROOM: Dp = 70.dp

private val LANDSCAPE_HEADER: Dp = 42.dp

// A desktop window has no gesture handle and, since the status strip went, nothing of the app's
// under the pane either — and a matched pane's last row lands wherever the division by the cell
// leaves it, which on some heights is the window's edge.
private val DESK_FOOT: Dp = 8.dp

private val PHONE_HEADER: Dp = 56.dp

private val PHONE_TITLE: Dp = 48.dp

private val PHONE_TITLE_INSET: Dp = 28.dp

// An upright bar this wide, a tablet's, holds the changes and still a whole title.
private val ROOMY_BAR: Dp = 600.dp

// Why this pane will never paint, when there is nothing on its surface to read instead. The
// node's own refusal about this pane stands in where the herd entry says nothing: a failure the
// global strip stayed quiet about — because the operator was on another pane when it arrived — is
// still the answer to why they are looking at an empty one now.
private fun streamFault(pane: PaneState, info: PaneInfo?): String? = (info?.detail ?: pane.refusal)?.takeUnless { pane.painted || !info.paints }

// The zoom sheet belongs to the terminal surface, so the control that opens it has nothing to open
// on a transcript. Withdrawing it outright is what the report is about: every one of these headers
// has something elastic in it, and a row that loses an item hands the width to whatever stretches.
// The portrait switch grew by the button's whole width; on a 360 dp phone and a 740 dp landscape
// the row rewrapped and the switch moved outright. Either way the segment under the thumb is not
// the one that gets tapped.
//
// So the control is measured whichever view is up, and placed only when it leads somewhere: the
// slot keeps its width and nothing beside it reflows. An unplaced child is neither painted nor
// hit — but its semantics outlive being unplaced, so those are cleared too. A reader offered a
// button that opens nothing is the inert affordance this header had taken out of it once already.
// Measured rather than given a constant because the button's width is its label's, and the label
// is the zoom: "fit" and "12.0×" are not the same slot.
@Composable
private fun ZoomSlot(pane: PaneState, surfaces: PaneSurfaces, shown: PaneView, button: Modifier = Modifier) {
    val opens = shown != PaneView.Conversation
    Layout(
        { surfaces.Zoom(pane, button) },
        if (opens) Modifier else Modifier.clearAndSetSemantics {},
    ) { measurables, constraints ->
        val slot = measurables.map { it.measure(constraints) }
        layout(slot.maxOfOrNull { it.width } ?: 0, slot.maxOfOrNull { it.height } ?: 0) {
            if (opens) slot.forEach { it.place(0, 0) }
        }
    }
}

// What the agent is doing, before the pane's name on a line whose badges have their own room.
@Composable
fun LineMark(info: PaneInfo?) {
    val status = info?.let(::statusOf) ?: AgentStatus.Unknown
    val said = statusWord(status).lowercase()
    val heard = if (status == AgentStatus.Unknown) Modifier else Modifier.announce("This agent is $said", urgent = status == AgentStatus.Blocked)
    Box(heard) { StatusMark(status, 8.dp, heat = Heat.Now) }
}

// The agent's state as the herd list draws it, colour and shape, on every pane including one with
// nothing to report, so the title beside it never moves. Anything wrong with the pane is a warning
// corner on it in the most serious one's colour; the badges themselves are composed unseen so each
// still says its own sentence to a reader.
@Composable
private fun StatusMarkFor(info: PaneInfo?, warnings: List<LineExtra>, backLabel: String, onBack: () -> Unit, onPrograms: (() -> Unit)?) {
    val tokens = Kampr.tokens
    val status = info?.let(::statusOf) ?: AgentStatus.Unknown
    val word = statusWord(status)
    val said = "This agent is ${word.lowercase()}"
    Box(
        Modifier
            .size(18.dp, PHONE_TITLE)
            .pointerInput(onBack, onPrograms) { detectTapGestures(onTap = { onBack() }, onLongPress = onPrograms?.let { open -> { open() } }) }
            .gestureAction(said, onBack, onLongClick = onPrograms, clickLabel = backLabel, longLabel = "Show the programs")
            .announce(said, urgent = status == AgentStatus.Blocked),
        contentAlignment = Alignment.Center,
    ) {
        StatusMark(status, 10.dp, heat = Heat.Now)
        warnings.firstNotNullOfOrNull { it.tone }?.let { IconGlyph(KamprIcons.warning, 10.dp, it, Modifier.align(Alignment.Center).offset(6.dp, (-7).dp)) }
        CompositionLocalProvider(LocalStatusUnseen provides true) { warnings.forEach { it.draw() } }
        Hint((listOf(word) + warnings.map { it.words }).joinToString(" · "), byTouch = onPrograms == null)
    }
}

// The name a pane had, held past the herd entry that carried it. A pane that leaves the herd takes
// its title and its geometry with it, and every fallback in this header is the raw id — which is
// what the operator saw when a shell exited. Monotone on purpose: nothing here is ever cleared,
// because the last thing the node said about this pane stays the last thing anyone knows.
@Composable
private fun rememberLastKnown(paneId: String, info: PaneInfo?): PaneInfo? {
    var last by remember(paneId) { mutableStateOf(info) }
    if (info != null) last = info
    return last
}

// What is wrong with the pane, the keyboard or the device, most serious first, then what is merely
// worth knowing. What the agent is doing is the mark before the name.
@Composable
fun paneExtras(pane: PaneState, info: PaneInfo?, readOnly: Boolean, gone: PaneGone?, shown: PaneView, onPrograms: () -> Unit): List<LineExtra> {
    val tokens = Kampr.tokens
    val programs = info?.program.orEmpty().size
    return listOfNotNull(
        info?.let(::programFailure)?.let { LineExtra(it, tokens.color.blocked, { ProgramFailureBadge(info) }) },
        gone?.let { LineExtra(goneWord(it), tokens.color.blocked, { GoneBadge(it) }) },
        pane.undelivered.takeIf { it > 0 }?.let { LineExtra("Not sent", tokens.color.blocked, { UnsentBadge(it) }) },
        LineExtra("No stream", tokens.color.blocked, { StreamBadge() }).takeIf { info?.detail != null && info.paints },
        LineExtra("Stale", tokens.color.working, { StaleBadge(shown) }).takeIf { pane.stale },
        LineExtra("Quiet", tokens.color.working, { QuietBadge() }).takeIf { pane.quiet },
        LineExtra(
            "Read-only",
            tokens.color.dim,
            {
                StatusBadge(
                    "Read-only",
                    tokens.color.dim,
                    tokens.color.surface,
                    label = "This device is read-only — it cannot type into the pane",
                    icon = KamprIcons.lockSmall,
                    outlined = true,
                )
            },
        ).takeIf { readOnly },
        usageExtra(pane),
        LineExtra(
            "$programs programs",
            draw = { ProgramsBadge(programs, onPrograms) },
            rows = { close ->
                MenuRow("$programs programs", {
                    close()
                    onPrograms()
                }, KamprIcons.shell)
            },
        ).takeIf { programs > 0 },
    )
}

// What the plan has used and when it comes back. A session being throttled says so by the reply box.
@Composable
private fun usageExtra(pane: PaneState): LineExtra? {
    if (pane.abilities.facts.none { it == "limits" || it == "billing" } || pane.session?.billing?.rateLimited == true) return null
    val limits = pane.limits ?: return null
    val words = usageChip(limits, wallClockMillis()) ?: return null
    val said = limitsWord(limits, wallClockMillis())
    return LineExtra(words, draw = {
        val tokens = Kampr.tokens
        StatusBadge(words, tokens.color.dim, tokens.color.surface, label = "Usage: $said", outlined = true)
    })
}

@Composable
fun portExtra(info: PaneInfo?): LineExtra? {
    if (info == null || info.ports.isEmpty() || !LocalForwards.current.enabled) return null
    val words = info.ports.joinToString(" ") { ":$it" }
    return LineExtra(
        words,
        draw = { Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) { PortChips(info) } },
        rows = { close ->
            val forwards = LocalForwards.current
            val browser = LocalUriHandler.current
            for (port in info.ports) {
                MenuRow(":$port", {
                    close()
                    forwards.open(ForwardTarget(info.nodeId, port), browser)
                }, KamprIcons.open, label = "Open port $port on ${forwards.nameOf(info.nodeId)}")
            }
        },
    )
}

// The machine a pane is on and the folder it is in.
@Composable
private fun placeOf(info: PaneInfo?): String {
    if (info == null) return ""
    val machine = LocalForwards.current.nameOf(info.nodeId).takeIf { it != info.nodeId }
    return listOfNotNull(machine, info.cwd?.let(::homeRelative)).joinToString("  ")
}

@Composable
private fun LineControls(paneId: String, views: List<PaneView>, shown: PaneView, onView: (PaneView) -> Unit, width: Dp, height: Dp, radius: Dp) {
    if (views.isEmpty() && !LocalManage.current.enabled) return
    Joined(radius = radius) {
        ViewButtons(views, shown, onView, width, height)
        NewButton(paneId, width, height)
        ActionsButton(paneId, width, height)
    }
}

private val PHONE_VIEWS = listOf(PaneView.Terminal, PaneView.Conversation)

@Composable
fun PaneScreenMobile(
    pane: PaneState,
    info: PaneInfo?,
    view: PaneView,
    surfaces: PaneSurfaces,
    landscape: Boolean,
    readOnly: Boolean,
    gone: PaneGone? = null,
    onBack: () -> Unit,
    onView: (PaneView) -> Unit,
    modifier: Modifier = Modifier,
    tab: List<PaneInfo> = emptyList(),
    onTab: (String) -> Unit = {},
    backLabel: String = "Back to the herd",
    onMap: (() -> Unit)? = null,
) {
    val tokens = Kampr.tokens
    val density = LocalDensity.current
    val safe = LocalSafeArea.current
    // The terminal paints edge to edge and insets its scrollable content by whatever the chrome
    // above it takes. A guessed constant is a row of the grid hidden behind the bar with no
    // scroll left to reach it, so the number comes off the bar's own layout.
    //
    // Which is also why the status bar is paid for *here*, inside the bar's own background, rather
    // than by padding the screen: the bar's ground still runs under the clock so no grid shows
    // through it, the bar grows by exactly the inset, and the number the terminal is handed grows
    // with it. Padding the screen would letterbox the grid, which is the one thing it must not do.
    var chrome by remember { mutableStateOf<Dp?>(null) }
    val presence = rememberWatchPresence(pane.id, info)
    val shown = viewOn(info, view)
    val named = rememberLastKnown(pane.id, info)
    var programsOpen by remember(pane.id) { mutableStateOf(false) }
    val openPrograms = { programsOpen = true }
    val views = if (info.switches) PHONE_VIEWS else emptyList()
    val phoneView = if (shown == PaneView.Split) PaneView.Terminal else shown
    val tabs = tabExtra(tab, pane.id, onTab, onMap = onMap)
    val ports = portExtra(info)
    BoxWithConstraints(modifier.fillMaxSize().background(tokens.color.surface2)) {
        val guessed = chrome ?: if (landscape) LANDSCAPE_HEADER else PHONE_HEADER
        // Never more of the window than leaves a reply box standing. The terminal is unaffected:
        // it paints edge to edge and insets its own scrollable content by what it measures.
        val inset = guessed.coerceAtMost((maxHeight - REPLY_ROOM).coerceAtLeast(0.dp))
        val changes = if (landscape || maxWidth >= ROOMY_BAR) changesExtra(info, if (landscape) LANDSCAPE_TOUCH else 40.dp) else null
        CompositionLocalProvider(LocalPaneChrome provides chrome?.let(::PaneChrome), LocalCovered provides (programsOpen || LocalCovered.current)) {
            when (shown) {
                PaneView.Conversation -> TopEdgeHeldAbove {
                    surfaces.Conversation(pane, info, Modifier.fillMaxSize().padding(top = inset))
                }

                else -> surfaces.Terminal(pane, info, Modifier.fillMaxSize())
            }
        }

        // The surface is painted first and the chrome floats over it, so composition order and
        // reading order disagree: without this a reader lands in the grid before the title.
        Column(
            Modifier
                .align(Alignment.TopStart)
                .fillMaxWidth()
                .readingOrder(-1f)
                .onGloballyPositioned { chrome = with(density) { it.size.height.toDp() } },
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(tokens.color.bar)
                    .edgeBottom()
                    .progressEdge(info?.programProgress, tokens.color.working)
                    .flipsTab(tab, pane.id, onTab)
                    .absolutePadding(left = (if (landscape) 4.dp else 0.dp) + safe.left, top = safe.top + 3.dp, right = 8.dp + safe.right, bottom = 3.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(if (landscape) 8.dp else 4.dp),
            ) {
                if (landscape) {
                    BackAction(backLabel, onBack, target = LANDSCAPE_TOUCH)
                    LineRoom(listOfNotNull(tabs, ports) + paneExtras(pane, info, readOnly, gone, shown, openPrograms) + listOfNotNull(changes), Modifier.weight(1f).height(LANDSCAPE_TOUCH)) {
                        LineName(info, paneName(named, pane), presence)
                    }
                    if (info.paints) ZoomSlot(pane, surfaces, shown, Modifier.height(LANDSCAPE_TOUCH))
                    LineControls(pane.id, views, phoneView, onView, 38.dp, LANDSCAPE_TOUCH, tokens.radii.md)
                } else {
                    // One row on a phone held upright, and one width for the title whatever the
                    // pane is doing: every status is the one mark before it, which names them all on
                    // a long press. A second row cost the grid a line, a line of status under the
                    // title moved the title, a status beside the controls pushed the switch out from
                    // under the thumb, and an icon per status after the title cut "kampr · claude"
                    // short on a 360 dp phone.
                    //
                    // The back target lies under the mark and the title rather than beside them, so
                    // the title starts just past the chevron and the target keeps its full width:
                    // the title takes no touches, and a tap on the mark goes back too.
                    Box(Modifier.weight(1f).height(PHONE_TITLE)) {
                        BackAction(backLabel, onBack, Modifier.size(TOUCH, PHONE_TITLE))
                        Row(
                            Modifier.fillMaxHeight().padding(start = PHONE_TITLE_INSET),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            StatusMarkFor(
                                info,
                                paneExtras(pane, info, readOnly, gone, shown, openPrograms),
                                backLabel,
                                onBack,
                                openPrograms.takeIf { !info?.program.isNullOrEmpty() },
                            )
                            KText(paneName(named, pane), tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f, fill = false).asHeading())
                            WatchersTag(presence.others, glyph = 13.dp, standalone = true)
                        }
                    }
                    changes?.draw()
                    listOfNotNull(tabs, ports).takeIf { it.isNotEmpty() }?.let { extras ->
                        val here = tab.indexOfFirst { it.id == pane.id }
                        LineMore(extras, if (tabs != null) "${here + 1}/${tab.size}" else ports?.words.orEmpty().substringBefore(' '), tokens.color.dim, thumb = true)
                    }
                    CompositionLocalProvider(LocalZoomGlyph provides true) {
                        if (info.paints) ZoomSlot(pane, surfaces, shown, Modifier.height(LANDSCAPE_TOUCH))
                    }
                    LineControls(pane.id, views, phoneView, onView, 36.dp, 40.dp, tokens.radii.md)
                }
            }
            gone?.let { GoneStrip(it, Modifier.fillMaxWidth()) }
        }

        // A pane that can never paint, in the space it was never going to fill. Gated on
        // `painted` rather than on the fault alone: a grid that arrived before the node lost its
        // herdr is still the last true thing about the pane, and `stale` is what says so.
        streamFault(pane, info)?.let {
            StreamNotice(it, Modifier.align(Alignment.Center).readingOrder(-0.4f).padding(24.dp))
        }

        // Over the surface, never in the chrome: the terminal insets its scrollable content by
        // the chrome it measures, so a notice that joined the bar would hide a row of the pane
        // behind the thing telling you about it.
        WatchNotice(
            presence,
            Modifier
                .align(Alignment.TopEnd)
                .readingOrder(-0.5f)
                .padding(top = (chrome ?: if (landscape) LANDSCAPE_HEADER else PHONE_HEADER) + 8.dp, end = 12.dp),
        )

        // The conversation surface renders its own prompt strip and reply box, so the terminal
        // chrome stands down rather than stacking a second one underneath it.
        // Nothing typed here can reach a pane the node no longer has, and a row of keys that
        // works perfectly and delivers nothing is the shape this codebase has paid for twice.
        //
        // **No answer chips here, on purpose.** The dialog is on the grid a few rows up, and the
        // key row under it types into the pane — so a chip is a second way to press a key the
        // reader can already see and already reach, taking a band of a phone screen off the grid
        // that is showing them what they are answering. The status badge in the header says
        // `blocked`, which is the part a terminal cannot say for itself. The conversation is where
        // the question has to be carried, because there the dialog is not on the screen at all.
        if (shown != PaneView.Conversation && gone == null) {
            Column(Modifier.align(Alignment.BottomStart).fillMaxWidth().readingOrder(1f)) {
                surfaces.KeyRow(pane, landscape, Modifier.fillMaxWidth())
            }
        }
    }
    if (programsOpen) {
        ProgramsSheet(paneName(named, pane), info?.program.orEmpty(), if (landscape) Breakpoint.Landscape else Breakpoint.Portrait) { programsOpen = false }
    }
}

@Composable
private fun LineName(info: PaneInfo?, name: String, presence: WatchPresence) {
    val tokens = Kampr.tokens
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
        LineMark(info)
        KText(name, tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f, fill = false).asHeading())
        WatchersTag(presence.others, glyph = 13.dp, standalone = true)
    }
}

// A frame that has stopped arriving is a fact about what is on the screen, and the eye gets it
// from a badge that a reader had no way to hear.
@Composable
private fun StaleBadge(shown: PaneView) {
    val tokens = Kampr.tokens
    // Named for the surface that is up. The grid says it a second way by washing out, and a
    // transcript says it no other way at all: a reader cannot date a message by looking at it, so
    // the badge is the whole signal and it may not be about a terminal nobody has open.
    val holding = when (shown) {
        PaneView.Terminal -> "showing the last grid"
        PaneView.Conversation -> "showing the last transcript that arrived"
        PaneView.Split -> "showing the last of both that arrived"
    }
    Box(Modifier.announce("Stale — this pane has stopped sending frames, $holding")) {
        StatusBadge("Stale", tokens.color.working, tokens.color.surface, icon = KamprIcons.warning, outlined = true)
    }
}

// The badge for the state nothing could see. Worded as what is known rather than as a diagnosis,
// because the client cannot tell which half of the node stopped — only that the two halves
// disagree. `working` and not `blocked`: it is a warning about the picture, not a question waiting
// on the operator, and the pane may still be perfectly reachable by typing.
@Composable
private fun QuietBadge() {
    val tokens = Kampr.tokens
    Box(
        Modifier.announce(
            "Quiet — this node says the pane is active but has sent no frames; what is shown may be out of date",
            urgent = true,
        ),
    ) {
        StatusBadge("Quiet", tokens.color.working, tokens.color.surface, icon = KamprIcons.warning, outlined = true)
    }
}

// Stale is about the inbound stream. Nothing said the other half — that what is being typed is
// going nowhere — and silence there is what let 136 keystrokes vanish unnoticed.
@Composable
private fun UnsentBadge(count: Int) {
    val tokens = Kampr.tokens
    val what = if (count == 1) "1 keystroke" else "$count keystrokes"
    Box(
        Modifier.announce(
            "$what did not reach this pane — nothing you type is being delivered",
            urgent = true,
        ),
    ) {
        StatusBadge("Not sent · $count", tokens.color.blocked, tokens.color.blockedBg, icon = KamprIcons.warning, outlined = true)
    }
}

// Never the raw id. `pane.id` is a node ULID and a herdr coordinate, and a header that falls back
// to it has told the operator their pane is gone in the one vocabulary that reads as a fault in
// the app. The name a pane had outlives the herd entry; what says it is over is the strip.
private fun paneName(info: PaneInfo?, pane: PaneState): String = info?.let(::paneTitle) ?: pane.id.substringAfter('/')

@Composable
fun PaneScreenDesktop(
    pane: PaneState,
    info: PaneInfo?,
    view: PaneView,
    surfaces: PaneSurfaces,
    readOnly: Boolean,
    gone: PaneGone? = null,
    onView: (PaneView) -> Unit,
    modifier: Modifier = Modifier,
    tab: List<PaneInfo> = emptyList(),
    onTab: (String) -> Unit = {},
    onSideBySide: (() -> Unit)? = null,
) {
    val tokens = Kampr.tokens
    val density = LocalDensity.current
    val safe = LocalSafeArea.current
    var chrome by remember { mutableStateOf<Dp?>(null) }
    val presence = rememberWatchPresence(pane.id, info)
    val shown = viewOn(info, view)
    val named = rememberLastKnown(pane.id, info)
    var programsOpen by remember(pane.id) { mutableStateOf(false) }
    Box(modifier.fillMaxSize().background(tokens.color.surface2)) {
        CompositionLocalProvider(
            LocalPaneChrome provides chrome?.let { PaneChrome(it, DESK_FOOT) },
            LocalCovered provides (programsOpen || LocalCovered.current),
        ) {
            Row(Modifier.fillMaxSize()) {
                // Split shares the width rather than pinning the terminal to a fixed one: on a
                // wide monitor a fixed width crops the grid and leaves the other half empty.
                if (shown != PaneView.Conversation) {
                    surfaces.Terminal(pane, info, Modifier.weight(1f).fillMaxHeight())
                }
                if (shown != PaneView.Terminal) {
                    TopEdgeHeldAbove {
                        surfaces.Conversation(
                            pane,
                            info,
                            Modifier.weight(1f).fillMaxHeight().padding(top = chrome ?: PANE_LINE),
                        )
                    }
                }
            }
        }

        Column(
            Modifier
                .align(Alignment.TopStart)
                .fillMaxWidth()
                .readingOrder(-1f)
                .onGloballyPositioned { chrome = with(density) { it.size.height.toDp() } },
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(tokens.color.bar)
                    .edgeBottom()
                    .progressEdge(info?.programProgress, tokens.color.working)
                    .absolutePadding(left = 13.dp + safe.left, top = safe.top, right = safe.right),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val place = placeOf(info)
                LineRoom(
                    listOfNotNull(tabExtra(tab, pane.id, onTab, onSideBySide), portExtra(info)) +
                        paneExtras(pane, info, readOnly, gone, shown) { programsOpen = true } +
                        listOfNotNull(changesExtra(info, PANE_LINE)),
                    Modifier.weight(1f).height(PANE_LINE),
                    place = place.takeIf { it.isNotEmpty() }?.let { { KText(it, tokens.type.captionSmall, tokens.color.mute, overflow = ELIDE_MIDDLE) } },
                ) { LineName(info, paneName(named, pane), presence) }
                if (info.paints) ZoomSlot(pane, surfaces, shown, Modifier.height(POINTER_TOUCH))
                LineControls(pane.id, if (info.switches) PaneView.entries else emptyList(), shown, onView, 36.dp, PANE_LINE, 0.dp)
            }
            gone?.let { GoneStrip(it, Modifier.fillMaxWidth()) }
        }

        streamFault(pane, info)?.let {
            StreamNotice(it, Modifier.align(Alignment.Center).readingOrder(-0.4f).padding(24.dp))
        }

        WatchNotice(
            presence,
            Modifier
                .align(Alignment.TopEnd)
                .readingOrder(-0.5f)
                .padding(top = (chrome ?: PANE_LINE) + 8.dp, end = 14.dp),
        )

        // The desktop breakpoint is not a desk. An Android tablet in landscape is 1280x800 dp,
        // which lands here, and it has no keys — so this layout offered no Escape, no Ctrl and no
        // arrow cluster to a device whose only keyboard is the one the app draws. What decides it
        // is therefore whether a keyboard is attached, and not how wide the window is.
        //
        // Terminal only, not Split: in Split the transcript has half the window and its own
        // composer at the bottom of it, and a full-width row of caps across both halves is a
        // second input surface laid over the first.
        if (shown == PaneView.Terminal && gone == null) {
            Column(Modifier.align(Alignment.BottomStart).fillMaxWidth().readingOrder(1f)) {
                if (keyRowNeeded()) surfaces.KeyRow(pane, compact = true, Modifier.fillMaxWidth())
            }
        }
    }
    if (programsOpen) {
        ProgramsSheet(paneName(named, pane), info?.program.orEmpty(), Breakpoint.Desktop) { programsOpen = false }
    }
}
