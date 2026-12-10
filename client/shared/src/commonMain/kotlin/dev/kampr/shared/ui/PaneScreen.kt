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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Placeable
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.PaneGone
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.model.watchersTag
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

private val DESK_HEADER: Dp = 42.dp

// A desktop window has no gesture handle and, since the status strip went, nothing of the app's
// under the pane either — and a matched pane's last row lands wherever the division by the cell
// leaves it, which on some heights is the window's edge.
private val DESK_FOOT: Dp = 8.dp

private val PHONE_HEADER: Dp = 56.dp

private val PHONE_TITLE: Dp = 48.dp

private val PHONE_TITLE_INSET: Dp = 28.dp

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

private fun statusLabel(status: AgentStatus): String? = when (status) {
    AgentStatus.Blocked, AgentStatus.Working, AgentStatus.Done -> statusWord(status)
    else -> null
}

@Composable
private fun StatusChip(info: PaneInfo?) {
    val tokens = Kampr.tokens
    val status = info?.let(::statusOf) ?: AgentStatus.Unknown
    val label = statusLabel(status) ?: return
    val tone = statusColor(status)
    Row(
        Modifier.announce("This agent is ${label.lowercase()}", urgent = status == AgentStatus.Blocked),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        StatusMark(status, 7.dp)
        StatusBadge(label, tone, if (status == AgentStatus.Blocked) tokens.color.blockedBg else tokens.color.surface)
    }
}

// The agent's state as the herd list draws it, colour and shape, on every pane including one with
// nothing to report, so the title beside it never moves. Anything wrong with the pane is a warning
// corner on it in the most serious one's colour; the badges themselves are composed unseen so each
// still says its own sentence to a reader.
@Composable
private fun StatusMarkFor(info: PaneInfo?, warnings: List<PaneStatus>, backLabel: String, onBack: () -> Unit, onPrograms: (() -> Unit)?) {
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
        StatusMark(status, 10.dp)
        warnings.firstOrNull { it.warns }?.let { IconGlyph(KamprIcons.warning, 10.dp, it.tone, Modifier.align(Alignment.Center).offset(6.dp, (-7).dp)) }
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

// What the header says *about* the pane rather than which pane it is. `words` is what the overflow
// pill lists when this one does not fit, and `tone` is what that pill borrows when this is the most
// serious one hidden.
private class PaneStatus(val words: String, val tone: Color, val agent: Boolean = false, val warns: Boolean = !agent, val draw: @Composable () -> Unit)

// One order on every layout: what the agent is doing first, then what is wrong with the pane, the
// keyboard or the device, most serious first. Every host keeps them after the controls, so a status
// arriving never moves a control.
@Composable
private fun paneStatuses(pane: PaneState, info: PaneInfo?, readOnly: Boolean, gone: PaneGone?, shown: PaneView, onPrograms: () -> Unit): List<PaneStatus> {
    val tokens = Kampr.tokens
    val agent = info?.let(::statusOf) ?: AgentStatus.Unknown
    val programs = info?.program.orEmpty().size
    return listOfNotNull(
        statusLabel(agent)?.let { PaneStatus(it, statusColor(agent), agent = true) { StatusChip(info) } },
        PaneStatus("$programs programs", tokens.color.dim, warns = false) { ProgramsBadge(programs, onPrograms) }.takeIf { programs > 0 },
        usageStatus(pane),
        info?.let(::programFailure)?.let { PaneStatus(it, tokens.color.blocked) { ProgramFailureBadge(info) } },
        gone?.let { PaneStatus(goneWord(it), tokens.color.blocked) { GoneBadge(it) } },
        pane.undelivered.takeIf { it > 0 }?.let { PaneStatus("Not sent", tokens.color.blocked) { UnsentBadge(it) } },
        PaneStatus("No stream", tokens.color.blocked) { StreamBadge() }.takeIf { info?.detail != null && info.paints },
        PaneStatus("Stale", tokens.color.working) { StaleBadge(shown) }.takeIf { pane.stale },
        PaneStatus("Quiet", tokens.color.working) { QuietBadge() }.takeIf { pane.quiet },
        PaneStatus("Read-only", tokens.color.dim) {
            StatusBadge(
                "Read-only",
                tokens.color.dim,
                tokens.color.surface,
                label = "This device is read-only — it cannot type into the pane",
                icon = KamprIcons.lockSmall,
                outlined = true,
            )
        }.takeIf { readOnly },
    )
}

// What the plan has used and when it comes back. A session being throttled says so by the reply box.
@Composable
private fun usageStatus(pane: PaneState): PaneStatus? {
    if (pane.abilities.facts.none { it == "limits" || it == "billing" } || pane.session?.billing?.rateLimited == true) return null
    val limits = pane.limits ?: return null
    val words = usageChip(limits, wallClockMillis()) ?: return null
    val tokens = Kampr.tokens
    val said = limitsWord(limits, wallClockMillis())
    return PaneStatus(words, tokens.color.dim, warns = false) {
        StatusBadge(words, tokens.color.dim, tokens.color.surface, label = "Usage: $said", outlined = true)
    }
}

// One line, end-aligned, most important first. What does not fit is counted in a pill that wears
// the most serious hidden status's colour and names them all on hover or a long press — never
// wrapped, because a header that grows a line insets the terminal under it, and every status change
// would shove the grid down. The unplaced badges keep their semantics, so a reader hears them all.
@Composable
private fun StatusLine(statuses: List<PaneStatus>, modifier: Modifier) {
    val gap = with(LocalDensity.current) { 6.dp.roundToPx() }
    SubcomposeLayout(modifier) { constraints ->
        // Unbounded, so a badge that does not fit is counted rather than ellipsized to fit.
        val loose = Constraints(maxHeight = constraints.maxHeight)
        val all = statuses.mapIndexed { index, status -> subcompose(index) { status.draw() }.map { it.measure(loose) } }
        val widths = all.map { row -> row.sumOf { it.width } }
        fun fits(count: Int, more: Int): Boolean = widths.take(count).sum() + gap * (count - 1).coerceAtLeast(0) + more <= constraints.maxWidth
        var shown = all.size
        var extra: Placeable? = null
        while (!fits(shown, extra?.let { it.width + gap } ?: 0) && shown > 0) {
            shown--
            val hidden = statuses.drop(shown)
            extra = subcompose("more-$shown") { MoreStatuses(hidden) }.single().measure(loose)
        }
        val height = if (constraints.hasBoundedHeight) constraints.maxHeight else (all.flatten().maxOfOrNull { it.height } ?: 0)
        layout(constraints.maxWidth, height) {
            var x = constraints.maxWidth
            extra?.let {
                x -= it.width
                it.place(x, (height - it.height) / 2)
                x -= gap
            }
            for (row in all.take(shown).asReversed()) {
                x -= row.sumOf { it.width }
                row.forEach { it.place(x, (height - it.height) / 2) }
                x -= gap
            }
        }
    }
}

@Composable
private fun MoreStatuses(hidden: List<PaneStatus>) {
    val tokens = Kampr.tokens
    val tone = hidden.first().tone
    Box(Modifier.clearAndSetSemantics {}) {
        StatusBadge("+${hidden.size}", tone, tokens.color.surface, icon = KamprIcons.warning.takeIf { tone != tokens.color.dim }, outlined = true)
        Hint(hidden.joinToString(" · ") { it.words })
    }
}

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
    BoxWithConstraints(modifier.fillMaxSize().background(tokens.color.surface2)) {
        val guessed = chrome ?: if (landscape) DESK_HEADER else PHONE_HEADER
        // Never more of the window than leaves a reply box standing. The terminal is unaffected:
        // it paints edge to edge and insets its own scrollable content by what it measures.
        val inset = guessed.coerceAtMost((maxHeight - REPLY_ROOM).coerceAtLeast(0.dp))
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
                    KText(paneName(named, pane), tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f).asHeading())
                    watchersTag(presence.others)?.let { KText(it, tokens.type.meta, tokens.color.mute) }
                    StatusLine(paneStatuses(pane, info, readOnly, gone, shown, openPrograms), Modifier.weight(1f).height(LANDSCAPE_TOUCH))
                    if (info.paints) ZoomSlot(pane, surfaces, shown, Modifier.height(LANDSCAPE_TOUCH))
                    if (info.switches) ViewSwitch(shown, onView, Modifier, compact = true)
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
                                paneStatuses(pane, info, readOnly, gone, shown, openPrograms).filterNot { it.agent },
                                backLabel,
                                onBack,
                                openPrograms.takeIf { !info?.program.isNullOrEmpty() },
                            )
                            KText(paneName(named, pane), tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f, fill = false).asHeading())
                            watchersTag(presence.others)?.let { KText(it, tokens.type.meta, tokens.color.mute) }
                        }
                    }
                    CompositionLocalProvider(LocalZoomGlyph provides true) {
                        if (info.paints) ZoomSlot(pane, surfaces, shown, Modifier.height(LANDSCAPE_TOUCH))
                    }
                    if (info.switches) ViewSwitch(shown, onView, Modifier, compact = true, glyphs = true)
                }
                NewAction(pane.id, target = LANDSCAPE_TOUCH)
                PaneManageAction(pane.id, target = LANDSCAPE_TOUCH)
            }
            TabStrip(tab, pane.id, onTab, onSideBySide = null, Modifier.absolutePadding(left = safe.left, right = safe.right), onMap)
            PortStrip(info, Modifier.absolutePadding(left = safe.left, right = safe.right))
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
                .padding(top = (chrome ?: if (landscape) DESK_HEADER else PHONE_HEADER) + 8.dp, end = 12.dp),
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
private fun ViewSwitch(view: PaneView, onView: (PaneView) -> Unit, modifier: Modifier, compact: Boolean = false, glyphs: Boolean = false) {
    Segmented(
        listOf("Terminal", "Conversation"),
        if (view == PaneView.Conversation) 1 else 0,
        { onView(if (it == 1) PaneView.Conversation else PaneView.Terminal) },
        modifier,
        what = "view",
        compact = compact,
        icons = listOf(KamprIcons.shell, KamprIcons.chat).takeIf { glyphs },
    )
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
                            Modifier.weight(1f).fillMaxHeight().padding(top = chrome ?: DESK_HEADER),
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
                    .absolutePadding(left = 12.dp + safe.left, top = 3.dp + safe.top, right = 8.dp + safe.right, bottom = 3.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KText(paneName(named, pane), tokens.type.bodyStrong, tokens.color.text, Modifier.asHeading(), maxLines = 1)
                paneStatuses(pane, info, readOnly, gone, shown) { programsOpen = true }.forEach { it.draw() }
                PortChips(info)
                Box(Modifier.weight(1f))
                if (info.paints) ZoomSlot(pane, surfaces, shown, Modifier.height(LANDSCAPE_TOUCH))
                if (info.switches) {
                    // Terminal first and Split last, in the order a pane is actually opened in: the
                    // switch led with the one view a pane never opens as, so the two that matter sat
                    // where the eye arrives second.
                    Segmented(
                        listOf("Terminal", "Conversation", "Split"),
                        when (shown) {
                            PaneView.Terminal -> 0
                            PaneView.Conversation -> 1
                            PaneView.Split -> 2
                        },
                        { index ->
                            onView(
                                when (index) {
                                    0 -> PaneView.Terminal
                                    1 -> PaneView.Conversation
                                    else -> PaneView.Split
                                },
                            )
                        },
                        what = "view",
                        compact = true,
                    )
                }
                NewAction(pane.id, target = LANDSCAPE_TOUCH)
                PaneManageAction(pane.id, target = LANDSCAPE_TOUCH)
            }
            TabStrip(tab, pane.id, onTab, onSideBySide, Modifier.absolutePadding(left = safe.left, right = safe.right))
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
                .padding(top = (chrome ?: DESK_HEADER) + 8.dp, end = 14.dp),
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
