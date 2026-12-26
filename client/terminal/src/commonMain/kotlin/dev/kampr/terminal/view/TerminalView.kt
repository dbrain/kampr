package dev.kampr.terminal.view

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.isHerdr
import dev.kampr.shared.model.isNative
import dev.kampr.shared.model.othersWatching
import dev.kampr.shared.model.reflowCols
import dev.kampr.shared.model.reflowNote
import dev.kampr.shared.model.watchersPhrase
import dev.kampr.shared.platform.Clipping
import dev.kampr.shared.platform.LocalClipboardRead
import dev.kampr.shared.platform.LocalDropArea
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.platform.PastedFiles
import dev.kampr.shared.platform.PickedFile
import dev.kampr.shared.platform.dropArea
import dev.kampr.shared.platform.filePickAvailable
import dev.kampr.shared.platform.pickFile
import dev.kampr.shared.platform.plainTextClip
import dev.kampr.shared.platform.rememberDropArea
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.terminalPalette
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalLooking
import dev.kampr.shared.ui.LocalMosaicCell
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalPaneChrome
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.breakpointOf
import dev.kampr.shared.ui.filePlace
import dev.kampr.shared.ui.gestureAction
import dev.kampr.shared.ui.recordPlace
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.MIN_PANE_COLS
import dev.kampr.shared.wire.MIN_PANE_ROWS
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.SizeMode
import dev.kampr.shared.wire.talks
import dev.kampr.terminal.PaneSession
import dev.kampr.terminal.PaneTool
import dev.kampr.terminal.file.Handover
import dev.kampr.terminal.file.handoverAfter
import dev.kampr.terminal.file.handoverLingers
import dev.kampr.terminal.file.handoverName
import dev.kampr.terminal.file.handoverOf
import dev.kampr.terminal.guard.SubmitGuard
import dev.kampr.terminal.input.ImeDismissal
import dev.kampr.terminal.input.InputSink
import dev.kampr.terminal.input.PaneChord
import dev.kampr.terminal.input.PaneScroll
import dev.kampr.terminal.input.PaneTextInput
import dev.kampr.terminal.input.clickReports
import dev.kampr.terminal.input.paneScrollKeys
import dev.kampr.terminal.input.paneTakesClicks
import dev.kampr.terminal.input.paneWheelBeatsTheRing
import dev.kampr.terminal.input.ringHidden
import dev.kampr.terminal.input.scrollTracing
import dev.kampr.terminal.render.GridPoint
import dev.kampr.terminal.render.GridRenderer
import dev.kampr.terminal.render.LogicalText
import dev.kampr.terminal.render.ModeSelector
import dev.kampr.terminal.render.ResolvedStyles
import dev.kampr.terminal.render.SelectedText
import dev.kampr.terminal.render.Selection
import dev.kampr.terminal.render.Steps
import dev.kampr.terminal.render.SurfaceRows
import dev.kampr.terminal.render.Target
import dev.kampr.terminal.render.TargetKind
import dev.kampr.terminal.render.TextCache
import dev.kampr.terminal.render.offersAt
import dev.kampr.terminal.review.ReviewSurface
import dev.kampr.terminal.review.historyEdgeLabel
import dev.kampr.terminal.review.historyEdgeSpoken
import dev.kampr.terminal.review.historyWarning
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private const val CURSOR_BLINK_MS = 530L

const val BOTTOM_CHROME_TAG = "pane bottom chrome"

private const val PREFS_DEBOUNCE_MS = 400L
private const val FONT_SETTLE_FRAMES = 120

// ADR 0010. The cursor line is the unit of speech, and a live region wired straight to `gridRevision`
// would speak over itself at frame rate — so it settles first and speaks the line once.
private const val SPEECH_SETTLE_MS = 450L

// How long the caret has to hold still before the band is moved to it. Long enough to cover a
// repaint's whole sweep — #380 measured those at several a second, and one is a single batch of
// writes — and short enough that a caret that really did move somewhere off screen is fetched
// back inside one repaint interval.
internal const val CARET_SETTLE_MS = 200L

private const val ECHO_EXPIRY_POLL_MS = 250L

// The harnesses measured to hide the caret for their whole run and still park it where the next
// character goes, so a hidden caret there is the text being typed rather than #499's `top`.
// Measured on pi 0.86.1 (#552); omp shares pi's records, not its terminal,
// and nobody has typed into one to look.
private val TYPES_BEHIND_A_HIDDEN_CARET = setOf("pi")

// The wash over the cells a click hit, and the rule under them. Light enough that the glyphs it
// covers are still read through it, which a `selectionWash` sized for an unread block is not.
private const val TARGET_WASH = 0.22f
private const val TARGET_RULE = 2f

// The card is placed at the click, not under it: a pointer sitting on its top-left corner hides
// the first characters of the thing it is naming.
private const val CARD_NUDGE = 10f
private val DESK_SHEET_WIDTH = 640.dp

// How far the viewport sits above the live edge, in rows, which is what "rows back" says.
//
// It was handed `historyRows` — the *depth of the ring* — so a pane with any scrollback at all told
// the operator they were hundreds of rows back while they sat exactly on the live edge, and said it
// in the accessibility text too. The operator read **448 rows back** off a pane they had never
// scrolled and reported, reasonably, that it *"never stayed with the live edge"*; the number was the
// ring, and it had been the ring since the strip was written.
private fun rowsBack(view: TerminalViewState, cellHeight: Float): Int = if (cellHeight <= 0f) {
    0
} else {
    ((view.scrollY - view.band.floor) / cellHeight).roundToInt().coerceAtLeast(0)
}

private fun headerInsetDp(breakpoint: Breakpoint): Float = when (breakpoint) {
    Breakpoint.Desktop -> 56f
    Breakpoint.Landscape -> 44f
    Breakpoint.Portrait -> 108f
}

// How long the window has to hold still before its size is asked for.
//
// A drag is hundreds of sizes, and each claim is a `herdr terminal session control` child. The
// coroutine is cancelled by the next size, so a drag costs one claim at the end of it rather than
// one per frame — and the `insetTop` this is measured against arrives a frame late, which this
// also absorbs.
private const val MATCH_SETTLE_MS = 250L

// What a refused claim gets: a handful of asks, seconds apart, and then silence until the view
// moves again.
//
// A refusal is a contended pane rather than a wrong one — herdr allows one controller at a time
// and refuses the second outright (#21), and a peer link can drop under an op — so the thing being
// waited for is a controller letting go, which is seconds. Bounded, because a pane that will not
// be claimed must not be asked for ever, and unnecessary on the way back: every geometry change,
// every reconnect and every return to the pane asks again anyway. This is only what covers a view
// that is *not* about to change, which is exactly the one whose operator sits looking at a pane
// the size of a postage stamp.
private const val MATCH_RETRY_MS = 2_000L
private const val MATCH_TRIES = 3

// Holds the pane at this view's geometry for as long as this view is open, and lets go when it is
// not — a switch to the conversation, a pane closed, a window that stopped being desk-sized, the
// switch turned off. ADR 0013.
//
// A `grow` is asked for only while the pane is short of the view, and that is read when the view
// asks rather than whenever the pane moves: read against the pane, a pane arriving grown would let
// its own hold go, the release would put it back, and the short pane would be asked for again.
//
// **The release the operator cannot send is the node's**, not this: a closed laptop never reaches
// here. What this covers is the ordinary end of a view; `session.rs` covers the rest.
private class KeyboardDown {
    var paint: PaintRect? = null
}

@Composable
private fun MatchTheView(
    paneId: String,
    io: PaneIo,
    view: TerminalViewState,
    on: Boolean,
    grow: Boolean,
    cols: Int,
    rows: Int,
    painted: Boolean,
    short: () -> Boolean,
) {
    // Whether the session actually took the pane. It may decline one already close enough to this
    // view to be worth a reflow, and everything below answers to *that* rather than to the switch:
    // a header saying a pane is held, and a release for a hold nobody took, are both lies.
    //
    // **A socket dying is how a matched hold ends** (ADR 0013 point 1): the node lets the lease go
    // with the socket and puts the pane back. So a reconnect arrives at a pane this client no
    // longer holds, and nothing else here moves on one — `cols` and `rows` are the *view's* own
    // geometry, which a dropped socket does not change, and `claimed` is remembered per pane. The
    // claim was therefore never re-issued and the header went on saying the desk sees this pane at
    // this shape, over a pane already given back.
    val live = LocalConnectionStatus.current is ConnectionStatus.Live
    // A view nobody can see holds nothing, so a phone in a pocket that reconnects claims nothing;
    // and coming back to it is the one moment a view whose hold somebody else took asks again.
    val looking = LocalLooking.current
    var claimed by remember(paneId) { mutableStateOf(false) }
    var claimedAt by remember(paneId) { mutableStateOf<Pair<Int, Int>?>(null) }
    var askedAt by remember(paneId) { mutableStateOf(looking.at) }
    LaunchedEffect(paneId, io) {
        io.holdsLost().filter { it == paneId }.collect { claimed = false }
    }
    LaunchedEffect(paneId, on, grow, cols, rows, live, grow && painted, looking) {
        if (!live || !on || !looking.shown) {
            claimed = false
            return@LaunchedEffect
        }
        delay(MATCH_SETTLE_MS)
        // A size that went away and came back inside the settle is a hold already at this view:
        // the keyboard's inset and the height it takes land a frame apart, and that frame alone
        // re-asked for the pane on every keyboard.
        //
        // Except on a return: the session may have let go of the pane while nobody could see it,
        // and it is the one that knows whether it still holds it.
        if (claimed && claimedAt == (cols to rows) && askedAt == looking.at) return@LaunchedEffect
        askedAt = looking.at
        if (grow && !claimed && !short()) return@LaunchedEffect
        repeat(MATCH_TRIES) { attempt ->
            if (attempt > 0) delay(MATCH_RETRY_MS)
            claimed = io.claimMatch(paneId, cols, rows, grow)
            claimedAt = (cols to rows).takeIf { claimed }
            if (claimed) return@LaunchedEffect
        }
    }
    // `matchHeld` is what stops this being a shape change nobody was told about: the pane's zoom
    // control says the pane is held while it is, whether the operator ticked the switch or their
    // screen size did, and it opens the panel the switch is on.
    // Snapshotted, because `onDispose` closes over the *state* and not over its value: read
    // straight, it sees `claimed` as it is when the effect is torn down, so the false-to-true flip
    // that follows a successful claim disposed the old effect and released a hold that had just
    // been taken. What this effect is holding is what it was set up with.
    DisposableEffect(paneId, claimed) {
        val holding = claimed
        view.matchHeld = holding
        onDispose {
            if (holding) {
                view.matchHeld = false
                io.releaseMatch(paneId)
            }
        }
    }
}

@Composable
fun TerminalView(
    pane: PaneState,
    session: PaneSession,
    io: PaneIo,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    val palette = remember(tokens) { tokens.terminalPalette() }
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val cache = remember(tokens) { TextCache(measurer, tokens.fonts.terminal) }
    val renderer = remember(cache) { GridRenderer(cache, ModeSelector()) }
    val styles = remember(palette) { ResolvedStyles(palette) }
    val rows = remember(pane) { SurfaceRows(pane) }
    ServePictures(pane, io)
    val guard = remember(pane, io, session) { SubmitGuard(pane, io, session.confirm) }
    val sink = remember(pane.id, io, session, guard) {
        InputSink(pane.id, io, session.latches, guard, session.keyTrace) { session.echo.typed(it, pane.cursor, pane.cells.cols) }
    }
    val logical = remember(rows) { LogicalText(rows) }
    val probe = session.grid
    val review = session.review
    val openPlace = LocalOpenPlace.current

    val clipboard = LocalClipboard.current
    // Read through our own actuals rather than `clipboard`: a `ClipEntry` has nothing common to read
    // out of it, so a Paste wired to it would be a button with no answer on any platform.
    val readClipboard = LocalClipboardRead.current
    val uris = LocalUriHandler.current
    val view = session.view
    val ground = palette.background(pane.styles[0])

    val scope = rememberCoroutineScope()
    fun copyText(text: String) = scope.launch { clipboard.setClipEntry(plainTextClip(text)) }
    // A node refuses a paste with an error naming this pane — too large, not base64, nowhere to
    // write — and that error is quiet everywhere else by design, so this is the only place on this
    // surface it can be said.
    LaunchedEffect(pane.refusal) { session.handover = handoverAfter(session.handover, pane.refusal) }
    LaunchedEffect(session.handover) {
        val shown = session.handover
        delay(handoverLingers(shown) ?: return@LaunchedEffect)
        if (session.handover == shown) session.handover = Handover.Idle
    }
    suspend fun handOver(picked: PickedFile) {
        session.handover = Handover.Going(handoverName(picked))
        session.handover = handoverOf(pane, io, picked)
    }
    val covered = LocalCovered.current || view.sheetOpen || view.menuAt != null || session.confirm.held != null
    val dropped = LocalDropArea.current ?: rememberDropArea()
    // The same handover as the attach button's, reached by the gesture a desk actually uses. A
    // clipboard with no file on it never gets here, so ctrl+v of ordinary text still goes to the
    // pane the way it always has.
    PastedFiles(!io.readOnly, covered, dropped, io.takesDrops) { handOver(it) }
    DisposableEffect(session) {
        session.onScreen++
        onDispose { session.onScreen-- }
    }
    SideEffect { session.attachable = !io.readOnly && filePickAvailable }

    val stillness = LocalReduceMotion.current
    var cursorOn by remember { mutableStateOf(true) }
    // A program that hides the caret (Claude draws its own) has nothing to blink, and each blink is
    // a repaint of the whole grid.
    val caretShown = pane.cursor.visible
    LaunchedEffect(pane, stillness, caretShown) {
        cursorOn = true
        if (stillness || !caretShown) return@LaunchedEffect
        while (true) {
            delay(CURSOR_BLINK_MS)
            cursorOn = !cursorOn
        }
    }

    fun reviewSurface() = ReviewSurface(rows, logical, rows.historyRows + pane.cursor.row, io.info(pane.id)?.isHerdr == true)

    // ADR 0010: what a screen reader is given instead of 74x30 cells. Review turns it off — the
    // reader walking the grid and the pane reading its caret line would speak over each other, and
    // only one of the two was asked for.
    var spokenLine by remember(pane.id) { mutableStateOf("") }
    LaunchedEffect(pane, logical, rows, review.active) {
        if (review.active) return@LaunchedEffect
        snapshotFlow { pane.gridRevision to pane.cursor }.collectLatest {
            delay(SPEECH_SETTLE_MS)
            val line = logical.lineAt(rows.historyRows + pane.cursor.row, pane.cursor.col).first.trim()
            spokenLine = if (line.isEmpty()) "blank line" else line
        }
    }

    // The frame that answers a scroll report. Gated so a pane nobody is tracing collects nothing:
    // `scrollTracing` is set at the entry point before anything composes, which is why reading a
    // plain `var` here is safe where reading one for the pane's *shape* was not.
    LaunchedEffect(pane, session) {
        if (!scrollTracing) return@LaunchedEffect
        snapshotFlow { pane.gridRevision }.collect { session.scrollTrace.arrived() }
    }

    // The frame that answers a keystroke, and the next frame the client paints after it. Always
    // on, because the herd shows what a keystroke costs in place of the node's ping to herdr.
    DisposableEffect(pane.id, session, io) {
        session.keyTrace.echoed = { io.echoed(pane.id, it) }
        onDispose { session.keyTrace.echoed = {} }
    }
    // A guess the pane never answered is taken back even when no frame comes to disagree with it
    // — a socket that died under it sends nothing at all.
    LaunchedEffect(session, session.echo.shown > 0) {
        while (session.echo.shown > 0) {
            delay(ECHO_EXPIRY_POLL_MS)
            session.echo.expire()
        }
    }
    LaunchedEffect(pane, session) {
        snapshotFlow { pane.gridRevision }.collect {
            val cells = pane.cells
            session.echo.frame(
                { col, row -> if (col in 0 until cells.cols && row in 0 until cells.rows) cells.codePointAt(col, row) else -1 },
                pane.cursor,
            )
            session.keyTrace.frame(pane.cursor.col, pane.cursor.row)
            withFrameNanos { }
            session.keyTrace.drawn()
        }
    }

    // Resolving the anchor against the surface as it is now is how a reader learns that the row
    // they were on has been repainted, or discarded outright. It never moves them.
    LaunchedEffect(pane, logical, rows) {
        snapshotFlow { pane.gridRevision }.collect { review.sync(reviewSurface()) }
    }

    BoxWithConstraints(modifier.fillMaxSize().dropArea(dropped).background(ground)) {
        val density = LocalDensity.current
        val breakpoint = breakpointOf(maxWidth, maxHeight)
        // The key row already stands off the gesture handle, so its measured height is normally
        // the taller of the two. The floor is for the layouts that have no key row at all — the
        // grid is still allowed under the handle, the controls floating over it are not.
        val safe = LocalSafeArea.current
        // **A question the agent is asking is not chrome.** This stood off a 52 dp answer strip as
        // well, and nothing has ever drawn one here — `PendingStrip` is the conversation's, and
        // `PaneScreen` refuses chips on this surface on purpose, because the dialog is on the grid
        // a few rows up and the key row under it types into the pane. The band of nothing was
        // visible on the desk, and it was counted: `viewRows` is measured in the content rectangle,
        // so a question opening took three rows off the view and the standing hold claimed the
        // pane at the smaller size — an agent's dialog reshaping the operator's pane twice, which
        // is the one thing rule 3 forbids.
        // A cell in a mosaic is landscape-shaped but wears a much shorter header, and guessing
        // from its own size is what would leave blank rows under the last line.
        val chrome = LocalPaneChrome.current
        val chromeTop = chrome?.top ?: headerInsetDp(breakpoint).dp
        val chromeBottom = max(
            session.keyRowHeight,
            with(density) { maxOf(safe.bottom, chrome?.bottom ?: 0.dp).toPx() },
        )
        val paint = PaintRect(
            width = with(density) { maxWidth.toPx() },
            height = with(density) { maxHeight.toPx() },
            insetTop = with(density) { chromeTop.toPx() },
            insetBottom = chromeBottom + session.indicatorHeight,
        )

        var fontEpoch by remember(cache) { mutableIntStateOf(0) }
        val base = remember(cache, fontEpoch) { cache.metrics(BASE_CELL_SP.sp) }
        val cols = pane.cells.cols
        val presets = remember(paint.width, cols, base) { zoomPresets(paint.width, cols, base.width) }
        val stored = io.prefs(pane.id).zoom

        // Nothing is adopted before the first grid.reset: the placeholder buffer is 80x24 and a
        // zoom taken against it sticks for the life of the pane.
        // insetTop arrives a frame late — the chrome above this surface has to be laid out before
        // it can be measured — and a scroll clamped against the guess stays clamped there.
        //
        // **And `base` is a key like any other.** The cell is measured twice: the first composition
        // lays out in whatever font is resolved at that moment and `cache.reprobe` corrects it a few
        // frames later — on the web that is the terminal face arriving over the network, and #380
        // measured the correction at 18 pixels a row against 10. A default derived from the first
        // reading and never revised is the same defect as one derived before the insets landed.
        // **The deepest ring this pane has shown, and not the one it is holding now.** The rows
        // above a short grid are what the fill has to spare, so a pane that has a ring is drawn at
        // fit-width with history above it and a pane with none is magnified to fill the height —
        // two different sizes for the same pane, and a harness picks between them by starting.
        // It takes herdr's ring away for as long as it holds the screen and gives it back on exit
        // (#498), so a `claude` that came and went halved the pane and put it back, on a phone
        // whose operator had touched nothing. A ring that goes away has not made the pane shorter.
        var deepestRing by remember(pane.id) { mutableIntStateOf(0) }
        if (rows.historyRows > deepestRing) deepestRing = rows.historyRows
        LaunchedEffect(pane.id, pane.painted, stored, presets) {
            if (!pane.painted || view.chosen || view.scrolled) return@LaunchedEffect
            if (stored != null) view.setZoom(stored, presets) else view.adoptDefault(DEFAULT_ZOOM)
        }
        val zoom = if (view.zoom > 0f) view.zoom else 1f
        val metrics = remember(cache, zoom, fontEpoch) { cache.metrics((BASE_CELL_SP * zoom).sp) }

        // **The standing intent, and the only automatic claim in the product.** It is 0012's op
        // under a setting the operator can see and turn off, not a second way to resize —
        // ADR 0013. The gate is the viewport *this surface* measured for itself rather than the
        // window's, so a split half and a phone in landscape fall out on the same test a phone
        // does; a mosaic cell can be desk-sized and is named separately.
        //
        // **In the cell it is drawing, once the operator has picked one.** The base cell is what
        // keeps the number a pure function of the *window* rather than of the pane, and that is
        // only in question while the zoom is derived: the fit ladder picks a zoom to suit the
        // pane's width, so asking in those cells would move the pane, which moves the zoom, which
        // asks again. A zoom the operator chose is a constant — it is not a function of the pane at
        // all — so measuring in its cells is as pure as the base cell was and is the only number
        // that is *true*. Measured in base cells and drawn at 1.6x, a 1624x1000 desk held the pane
        // at 32 rows and showed 21 of them: the operator's report was "it fits the pane but it
        // leaves a few blank lines at the bottom and i need to scroll up to see the claude logo
        // top". Claude Code anchors its composer to the last row of whatever grid it is given, so
        // every one of those rows is a row of the record and none of it is blank tail.
        val viewCell = if (view.chosen) metrics else base
        val keyboard = with(density) { safe.ime.toPx() }
        val keyboardDown = remember { KeyboardDown() }
        if (keyboard <= 0f) keyboardDown.paint = paint
        val (viewCols, viewRows) = viewGrid(restingView(paint, keyboardDown.paint, keyboard), viewCell.width, viewCell.height)
        val roomToMatch = viewCols >= MIN_PANE_COLS && viewRows >= MIN_PANE_ROWS
        val matchAsked = view.matchView ?: io.prefs(pane.id).matchView
        // A board run is a pty this node forked for a job of its own, with its geometry fixed when
        // the run started and no operator desk to trample — rule 3's other half. A live agent run
        // is the operator's to take over (docs/28), so it is sized like any session; a finished
        // one has nothing left to size.
        val ownPane = io.info(pane.id)?.fleet?.let { !it.isAgents || it.isFinished } == true
        // Below a desk the default is the operator's call rather than nothing: a pane shorter or
        // narrower than the view is enlarged in that dimension and never shrunk in either, so a
        // phone gets the rows its screen has without taking a desk's columns away.
        val mayHold = !io.readOnly && !ownPane && !LocalMosaicCell.current
        val deskSized = roomToMatch && breakpoint == Breakpoint.Desktop
        val exact = mayHold && roomToMatch && (matchAsked ?: deskSized)
        val grow = mayHold && !exact && !deskSized && matchAsked != false && io.growsPanes
        val matching = exact || grow
        MatchTheView(pane.id, io, view, matching, grow, viewCols, viewRows, pane.painted) {
            pane.painted && (pane.cells.cols < viewCols || pane.cells.rows < viewRows)
        }

        // Looking, not claiming: the node re-lays its own copy of the screen and the PTY keeps
        // its size (docs/17 §3), so this needs none of the hold's ceremony.
        val paneInfo = io.info(pane.id)
        val reflowAsked = view.reflowView ?: io.prefs(pane.id).reflow
        val reflowTo = reflowCols(paneInfo, viewCols, deskSized, LocalMosaicCell.current, reflowAsked)
        LaunchedEffect(pane.id, reflowTo) { io.reflow(pane.id, reflowTo) }
        DisposableEffect(pane.id) { onDispose { io.reflow(pane.id, null) } }

        // **The bar is travel, never fit.** Everything above measured the view without it, because
        // a bar that took rows off `viewRows` reshaped a held pane each time columns went off screen
        // and back. Everything below rests the grid above it, so the row being typed into is never
        // behind it. Columns are the only thing it reports, and that reading does not move with the
        // height, so the room it takes cannot flip it.
        val columnsOff = columnWindow(view.panX, paint.width, cols, metrics.width).columnsOff
        val stage = if (columnsOff && session.columnBarHeight > 0f) {
            paint.copy(
                insetBottom = paint.insetBottom + session.columnBarHeight,
            )
        } else {
            paint
        }

        LaunchedEffect(cache, zoom) {
            repeat(FONT_SETTLE_FRAMES) {
                withFrameNanos { }
                if (cache.reprobe((BASE_CELL_SP * zoom).sp)) fontEpoch++
            }
        }

        var carriedTotal by remember(pane.id) { mutableIntStateOf(rows.total) }
        // A ring that was thrown away and started again is re-delivery, not output: atuin's history
        // search takes the alternate screen (`?1049h`, measured — probe #475) and the node stops
        // vouching for the shell's ring for as long as it is up, so pressing up and pressing escape
        // is the whole ring leaving and arriving inside a second. Carrying that moved a parked
        // reader by three hundred rows and the discard's own clamp at zero meant the two moves
        // could never cancel — the operator's *"the terminal scroll up and I need to manually
        // scroll down"*. The surface is re-based on what came back instead.
        var carriedRestarts by remember(pane.id) { mutableIntStateOf(rows.restarts) }
        if (rows.restarts != carriedRestarts) {
            carriedRestarts = rows.restarts
            carriedTotal = rows.total
        }
        if (rows.total != carriedTotal) {
            view.carryHistory(rows.total - carriedTotal, metrics.height)
            carriedTotal = rows.total
        }

        // Where the caret has *stopped*, counted from the bottom of the surface, which is the only
        // coordinate the band is a function of and the only one history arriving leaves alone.
        //
        // The live caret cannot be used. The band translates with it one pixel per pixel, so an
        // excursion wider than the band drags the viewport in both directions once per frame — and
        // a full-screen redraw is exactly that excursion the moment the grid is taller than the
        // rectangle it is shown in. #380 fixed the shallow case; the operator on a zoomed-in desk
        // watched the deep one: "sometimes it flashes and sort of scrolls up then down". A repaint
        // walks the caret home and back inside one batch of writes and rests where it stops, so
        // waiting for it to hold still tells the sweep and the destination apart with nothing else
        // to go on.
        //
        // Re-seeded rather than settled on the pane's first real grid: before `painted` the buffer
        // is the 80x24 placeholder, and waiting out an interval on that would open every pane on
        // the wrong band.
        val below = rows.liveRows - pane.cursor.row
        var settledBelow by remember(pane.id, pane.painted) { mutableIntStateOf(below) }
        // Keyed on the reading rather than collected from a `snapshotFlow`: a resize changes how
        // many rows sit below the caret without moving the caret, and this is the reading that
        // sees it. Re-keying is the cancellation — a caret that has not stopped never reaches the
        // assignment.
        // **Symmetric, and it has to be**: a full-screen repaint sweeps the caret from the top of
        // its block to the bottom, so a caret reading that has got smaller is as likely to be a
        // sweep as it is to be output. #380 is that defect and `aRepaintThatSweepsTheCaretAcross`
        // `ATallGridMovesNothing` is the guard. The *record's* end is the reading that can tell
        // the two apart — see `settledContent` below.
        LaunchedEffect(pane.id, below) {
            delay(CARET_SETTLE_MS)
            settledBelow = below
        }

        // And where the *record* stops, which on a herdr pane is a different row: the desk chose
        // the height, the shell filled as much of it as it filled, and the rest is blank tail.
        //
        // Settled for the same reason the caret is, and on the same clock. A redraw that blanks a
        // block and rewrites it takes the content end to the top of that block and back inside one
        // batch of writes, and a floor that followed it would drag a following viewport up and
        // straight back down — which is #428's flash arriving by the other of the two floors.
        // `collectLatest` is the whole of that rule: a reading that does not survive the interval
        // is never taken.
        //
        // Off the cells and therefore out of an effect, never out of the composition. The walk is
        // cheap but `pane.gridRevision` is not a thing this composable reads today, and reading one to
        // key a walk on would put every line of this function behind every frame the pane paints.
        // What it costs instead is one walk per quiet interval — and none at all while a pane is
        // painting, because a flow that is restarted never reaches its own body.
        var settledContent by remember(pane.id, pane.painted) {
            mutableIntStateOf(rows.contentBelow(pane.cursor.row))
        }
        // Keyed on everything the holder above is keyed on: an effect that outlives its holder
        // writes to the one the first frame replaced, and the floor freezes at that frame — a
        // tab born 40 rows tall and grown to 53 left claude's mode line under the column bar.
        LaunchedEffect(pane, rows, pane.painted) {
            snapshotFlow { pane.gridRevision }.collectLatest {
                // **The wait is one-way here, and only here.** The record ending *further down*
                // the grid is output — a repaint can blank rows and shorten it, and that is the
                // reading worth waiting out, but nothing about a repaint makes the record longer
                // than it was. So a shorter distance to the bottom is taken at once and a longer
                // one settles.
                //
                // Waiting out both directions is what left the newest output below the fold for
                // `CARET_SETTLE_MS` after every command that printed anything — the operator's
                // *"it initially drew fine then started walking back up when CMD was done, two
                // jumps up"*, the two being this reading and the caret's landing on their own
                // clocks. The walk is bounded by the blank tail, so the common case is a row.
                val now = rows.contentBelow(pane.cursor.row)
                if (now < settledContent) {
                    settledContent = now
                    return@collectLatest
                }
                delay(CARET_SETTLE_MS)
                settledContent = rows.contentBelow(pane.cursor.row)
            }
        }

        // Where the surface is allowed to rest. Re-derived every frame rather than placed once,
        // because the two things that move it — the caret, and the height of the rectangle the
        // keyboard leaves behind — both move long after the first paint. Placing it once is why
        // raising the keyboard took the prompt off the top and left the operator typing blind.
        //
        // The caret is content wherever it is, so the content can never end above it — the two
        // readings settle on their own clocks and only the smaller of the two is a distance the
        // surface may be held off the bottom by.
        val contentBelow = min(settledContent, settledBelow)
        // **Room for the ring the node is holding and has not handed over.** A harness takes
        // herdr's ring away for as long as it holds the screen and gives the same rows back on
        // exit (#498), and the surface it is on shrinks and grows by the whole of it — so the end
        // of the record, which is where a follower rests, was hauled off the bottom of the screen
        // when `claude` started and dropped back onto it seconds after it exited, twice per
        // session, on a phone whose operator had touched nothing. The operator: *"if I didn't
        // manually scroll up I want it to follow the bottom"*.
        //
        // Reserving it keeps the travel and the floor exactly where they were: the rows are not
        // held so nothing is drawn there, and when they come back they land in the space that was
        // already theirs rather than pushing the pane down a screen.
        val reserved = (deepestRing - rows.historyRows).coerceAtLeast(0) * metrics.height
        val band = caretBand(
            stage,
            rows.total,
            rows.total - settledBelow,
            rows.total - contentBelow,
            metrics.height,
            rows.liveRows,
            reserved,
        )
        view.band = band
        view.viewportHeight = stage.contentHeight
        view.contentFloor =
            contentFloor(stage, rows.total, rows.total - contentBelow, metrics.height, rows.liveRows)
        var placedCell by remember(pane.id) { mutableFloatStateOf(0f) }
        if (placedCell != metrics.height) {
            placedCell = metrics.height
            view.placeOnFloor(band.floor)
        }
        // A reader who is following and on the floor stays on it (`rest`); one resting higher in
        // the band stays exactly where they are for as long as the caret is on screen, and is
        // moved the least the band allows when it is not.
        //
        // A reader who has parked is not moved at all. The floor used to be held under them as
        // well — `max(scrollY, floor)` — and that is the other half of the report: the bottom of a
        // tall grid sits below the floor, so every hand that reached it was thrown back to the
        // caret by the next frame. Typing is what puts a parked reader back on the live edge, and
        // it is the only thing that does.
        //
        // Review positions the viewport from the row being read and reaches rows the band holds
        // off, so it is the one surface the band does not govern.
        // The keyboard is the one screen shift the operator does not ask for by typing: it takes
        // the content rectangle's bottom up, and a surface that keeps the caret on screen by
        // letting it rest at the bottom of what is left leaves the options under the caret behind
        // the keys. Re-arming the floor is the same answer a send gives — the caret stands at the
        // top of what is left and the options read in the rows under it.
        LaunchedEffect(safe.ime) {
            if (safe.ime > 0.dp) view.reanchor()
        }

        LaunchedEffect(band, review.active, view.following, view.reanchor) {
            if (review.active) return@LaunchedEffect
            if (view.following) view.rest(band)
        }

        // Every byte this client sends the pane, and the two things that owe it an answer. The
        // viewport goes back to following, because typing is a request to be shown what you typed
        // and a hand that parked below the live edge has no other way back. And the handover line
        // stands down: "<name> is on the agent's machine, and its path is typed in" is a fact about
        // a composer that stops being true the moment anything else is typed into it.
        LaunchedEffect(sink, session) {
            snapshotFlow { sink.sends }.drop(1).collect {
                view.followAgain()
                view.reanchor()
                if (session.handover is Handover.Sent) session.handover = Handover.Idle
            }
        }

        val edgeLabel = historyEdgeLabel(reviewSurface())
        val edgePad = if (edgeLabel == null) 0f else with(density) { HISTORY_EDGE_DP.toPx() }
        val geometry = terminalGeometry(
            stage, cols, rows.total, metrics.width, metrics.height, view.panX, view.scrollY,
            edgePad, reserved,
        )
        view.minPanX = geometry.minPanX
        view.maxScroll = geometry.maxScroll

        LaunchedEffect(pane.findAt) {
            val hit = pane.findAt ?: return@LaunchedEffect
            pane.findAt = null
            val last = rows.total - 1
            view.show(hit.fromBottom, metrics.height, followCursorPan(view.panX, geometry.minPanX, hit.col, metrics.width, stage.width))
            view.selection = Selection(GridPoint(last - hit.fromBottom, hit.col), GridPoint(last - hit.endFromBottom, hit.endCol))
        }

        // The review cursor is the reader's; the viewport follows it rather than the other way
        // round, so what is spoken and what is painted are the same row.
        LaunchedEffect(review.active, review.row, review.reads, geometry.originY) {
            if (!review.active) return@LaunchedEffect
            val top = geometry.originY + review.row * metrics.height
            // Row 0 reveals the mark that says where the record stops, rather than stopping flush
            // against the header with it still above the fold.
            val wanted = stage.insetTop + if (review.row == 0) geometry.originY - geometry.edgeTop else 0f
            val shift = when {
                top < wanted -> wanted - top
                top + metrics.height > stage.contentBottom -> stage.contentBottom - top - metrics.height
                else -> 0f
            }
            if (shift != 0f) view.scrollY = (view.scrollY + shift).coerceIn(0f, view.maxScroll)
        }

        // Asked of `following`, not of scroll zero. Scroll zero is the bottom of the surface and
        // stopped being where a follower rests at #175; the caret band moved it again. A pane at a
        // zoom the operator picked overflows both axes, and gating this on the bottom left the
        // caret two screen widths off the right edge with no frame able to bring it back (#380).
        // **And a caret the program has hidden is not chased at all.** Hiding the cursor is what
        // every full-screen program does before painting a frame it owns, and where it leaves the
        // thing while it is hidden means nothing: `top` sets `?25l` and parks it at column 92 of a
        // 94-column pane for its whole run (#499). Chasing that took a phone two screen-widths to
        // the right on a pane nobody had panned — the operator's *"it scrolled right a bunch
        // opening top … I couldn't see anything without scrolling left again"*. The axis is left
        // exactly where it is rather than handed back, because a hand that panned still owns it.
        // pi is the exception: it hides the caret for its whole run and types behind it (#552).
        // The column chased is the guessed caret's, so the pan a typed key needs happens with the
        // key and not again, under the reader, when the pane answers it.
        val chased = session.echo.caret(pane.cursor).col
        LaunchedEffect(pane.cursor, chased, view.followCursor, view.following) {
            if (!pane.cursor.visible && io.info(pane.id)?.agent !in TYPES_BEHIND_A_HIDDEN_CARET) {
                return@LaunchedEffect
            }
            if (view.followCursor && view.following && !view.pinching) {
                view.chaseCursor(
                    followCursorPan(
                        view.panX,
                        geometry.minPanX,
                        chased,
                        metrics.width,
                        stage.width,
                    ),
                )
            }
        }

        var toPane by remember(pane.id) { mutableStateOf<PaneScroll?>(null) }
        LaunchedEffect(view.flings, stillness) {
            if (stillness) {
                view.velocityX = 0f
                view.velocityY = 0f
                return@LaunchedEffect
            }
            coast(view, probe) { toPane }
        }

        // Only a zoom the operator picked is worth storing; writing the computed default back
        // would freeze it against a later geometry change.
        LaunchedEffect(view.zoom, view.remembered, view.chosen) {
            if (!view.chosen || !view.remembered) return@LaunchedEffect
            delay(PREFS_DEBOUNCE_MS)
            io.send(ClientMsg.SetPrefs(pane.id, mapOf("zoom" to formatZoom(view.zoom))))
        }

        probe.originX = geometry.originX
        probe.originY = geometry.originY
        probe.cellWidth = metrics.width
        probe.cellHeight = metrics.height
        probe.cols = cols.coerceAtLeast(1)
        probe.totalRows = rows.total.coerceAtLeast(1)
        probe.historyRows = rows.historyRows
        probe.contentTop = stage.insetTop
        probe.contentBottom = stage.contentBottom

        // One copy and one paste on this surface, reached three ways: the selection pill, the
        // keyboard chord, and the grid's own context menu. A second implementation of either is
        // how two of them come to disagree about bracketing, about the read-only rule, or about
        // whether the pill goes away afterwards.
        fun copySelection() {
            val selection = view.selection ?: return
            copyText(logical.copy(selection))
            view.selection = null
        }

        // A desk's convention, and only a desk's: Android announces every clipboard write, and a
        // finger already has the pill. The selection stays up so the pill can still be used.
        LaunchedEffect(view, logical) {
            snapshotFlow { view.mouseSelections }.drop(1).collect {
                view.selection?.let { clipboard.setClipEntry(plainTextClip(logical.copy(it))) }
            }
        }

        LaunchedEffect(pane, logical) {
            var held: SelectedText? = null
            snapshotFlow { view.selection to pane.gridRevision }.collect { (selection, _) ->
                val was = held
                held = when {
                    selection == null -> null
                    was == null || was.selection != selection -> SelectedText.capture(selection, logical::rowAt)
                    else -> was.follow(logical::rowAt, rows.total).also { view.selection = it.selection }
                }
            }
        }

        // Bracketed by `InputSink.paste`, so a multi-line paste reaches a shell as one block rather
        // than executing line by line (#9), and inspected by the guard on the way past like
        // anything else that arrives carrying its own Enter. The selection goes first: the read is
        // what raises Android's clipboard notice, and leaving the pill up under it reads as a press
        // that did nothing.
        //
        // Null on a read-only device rather than present-and-refusing, which is `ManageLayer`'s
        // rule for everything a write can reach — the pill and the menu both read it as "offer
        // nothing", and the chord as "do nothing".
        val pasteIntoPane: (() -> Unit)? = if (io.readOnly) {
            null
        } else {
            {
                view.selection = null
                scope.launch {
                    when (val clipping = readClipboard()) {
                        null -> session.handover = Handover.Refused("Nothing on the clipboard to paste.")
                        is Clipping.Words -> sink.paste(clipping.text)
                        is Clipping.File -> handOver(clipping.file)
                    }
                }
            }
        }

        val info = io.info(pane.id)

        // A tap on a control the *program* drew. Kampr's own targets come first and this is what
        // happens when there are none: the same hand-off the wheel makes, in the one direction a
        // grid could not otherwise be reached. Claude Code's `/diff` panel has a ✕ that a report on
        // its cell presses; nothing here could press it, which is the whole of the report (#480).
        //
        // Gated exactly as `scrollToPane` is, and for the same reasons: a read-only device sends no
        // pty bytes at all, a pane Kampr holds a ring for is showing rows the program's screen does
        // not have, and `paneTakesClicks` follows the program's own mouse mode, or fails closed on
        // everything but a harness that was probed where the node could not say.
        //
        // The cell is the *surface's* and the report has to name a row of the program's own screen,
        // which is why history is refused outright rather than subtracted off: a pane Kampr holds a
        // ring for is a pane Kampr scrolls itself, and with no ring the two indices are the same
        // row. The bounds check is what says so out loud.
        fun clickedInto(cell: GridPoint) {
            if (io.readOnly) return
            if (!paneTakesClicks(info?.agent, info?.cmd, info?.modes)) return
            if (rows.historyRows > 0 || cell.row < 0 || cell.row >= rows.liveRows) return
            for (report in clickReports(cell.col, cell.row)) {
                io.send(ClientMsg.InputText(pane.id, report, typed = true))
            }
        }

        fun tapped(position: Offset, by: PointerType) {
            view.menuAt = null
            if (view.selection != null) {
                view.selection = null
                view.aimOff()
                return
            }
            val cell = probe.cellAt(position)
            // Kampr's to open, and never the program's to be clicked as well: one press acting
            // twice would act once on a machine the operator is not looking at.
            styles.sync(pane.styles)
            pictureAt(rows, styles, pane.pictures, cell)?.let {
                openPlace(recordPlace(pane.id, it))
                return
            }
            val declared = pane.links.getOrNull(logical.linkAt(cell.row, cell.col))
            if (declared != null) {
                val link = TerminalViewState.Aimed(Target(declared, TargetKind.Link), logical.linkSpan(cell.row, cell.col))
                view.aim(Steps(listOf(link), 0), position)
                return
            }
            val (line, offset) = logical.lineAt(cell.row, cell.col)
            // The route is gated on a device that may send input, and the whole argument for a
            // client-minted file id is that such a device can already `cat` the file. A device
            // that may not type is offered the string instead of the bytes. A mouse has the double
            // click for what only copies.
            // An agent's reply box and the hints under it are where a finger goes to type.
            val toType = info?.agent != null && cell.row - rows.historyRows >= pane.cursor.row
            val offers = offersAt(line, offset, info?.cwd, opens = !io.readOnly, copies = by != PointerType.Mouse && !toType)
            val aimed = offers?.let { Steps(it.all.map { target -> TerminalViewState.Aimed(target, logical.spanOf(cell.row, target.range)) }, it.at) }
            view.aim(aimed, position)
            // Text that can only be copied is an offer beside the tap, never instead of it.
            if (offers == null || offers.here.kind == TargetKind.Text) {
                clickedInto(cell)
                session.openKeyboard()
            }
        }

        val visibleRows = (stage.contentHeight / metrics.height).toInt().coerceAtLeast(1)
        val transcript = info.talks
        val gridSummary = buildString {
            append("Terminal grid, $cols columns by ${rows.liveRows} rows")
            append(", cursor on row ${pane.cursor.row + 1}, column ${pane.cursor.col + 1}")
            if (rows.historyRows > 0) append(", ${rows.historyRows} rows of history above")
            historyWarning(reviewSurface())?.let { append(", $it") }
            if (pane.stale) append(", stale — frames have stopped arriving")
            if (io.readOnly) append(", read-only")
            // Read when the grid is reached rather than pushed: the pane's own notice is what
            // announces an arrival, and this is what answers the question afterwards.
            watchersPhrase(othersWatching(info))?.let { append(", $it") }
            append(
                if (transcript) {
                    ". A cell grid does not linearise; the Conversation view of this pane is " +
                        "ordinary text and is the surface to read it on."
                } else {
                    ". Only the line under the cursor is spoken."
                },
            )
        }

        // A program that holds the alternate screen keeps no ring behind it (#387), so a gesture
        // over one moved nothing at all — the report was "some terminals I can't scroll up on,
        // unclear why". The scroll goes to the program instead, which is what every terminal does
        // and what herdr already does at the desk: the wheel by the notch, a finger by the row,
        // once the surface underneath is spent. `paneScrollKeys` decides whether anything may be
        // sent at all and in what dialect; a read-only viewer sends nothing whatever it says,
        // because these are pty bytes.
        // **Remembered, because it carries travel and a pump.** A drag's leftover fraction of a
        // row was always meant to survive to the next frame, and a fresh instance every
        // recomposition could only keep it by accident — a spent surface stops writing `scrollY`,
        // so nothing recomposes mid-drag and the same instance happened to live. Travel not yet
        // sent, and the frame the pump is waiting on, cannot be built on that.
        val keptScroll = rows.historyRows > 0
        val ringHidden = ringHidden(pane, info)
        val scrollToPane = remember(pane.id, io.readOnly, keptScroll, ringHidden, info?.agent, info?.cmd, info?.modes) {
            when {
                io.readOnly -> null

                keptScroll && !paneWheelBeatsTheRing(info?.agent, info?.cmd, info?.modes, ringHidden) -> null

                else -> paneScrollKeys(info?.agent, info?.cmd, info?.modes)?.let { keys ->
                    PaneScroll(keys, session.scrollTrace, scope, session.clock) { report ->
                        io.send(ClientMsg.InputText(pane.id, report, typed = true))
                    }
                }
            }
        }
        // A program given the wheel is given everything above its own screen too: the ring under
        // it, and the room `reserved` keeps for a ring the node took away, are rows a hand could
        // otherwise spend its way up through before the first notch reached the program.
        view.ceiling = if (scrollToPane != null && (keptScroll || reserved > 0f)) {
            (rows.liveRows * metrics.height - stage.contentHeight).coerceAtLeast(0f)
        } else {
            Float.POSITIVE_INFINITY
        }
        LaunchedEffect(scrollToPane) {
            val program = scrollToPane ?: return@LaunchedEffect
            snapshotFlow { pane.gridRevision }.drop(1).collect { program.answered() }
        }
        DisposableEffect(scrollToPane) { onDispose { scrollToPane?.close() } }
        SideEffect { toPane = scrollToPane }

        // A gesture detector keeps the lambda it started with for as long as its keys stand, so
        // what it uses is read through these. A lambda for the tap and not `::tapped`: a reference
        // to a local function equals the one before it, so the state never took the new one.
        val presetsNow by rememberUpdatedState(presets)
        val stageNow by rememberUpdatedState(stage)
        val onTap by rememberUpdatedState { at: Offset, by: PointerType -> tapped(at, by) }

        Box(
            Modifier
                .fillMaxSize()
                // The grid paints into a Canvas, so nothing under the pointer asks for a cursor
                // and the whole terminal hovered as a plain arrow. It is a surface a mouse selects
                // text on — `mouseGesture` drags a selection out of it — so it wears the I-beam,
                // selection or no selection, menu or no menu. `pressable` is for controls and
                // would be wrong here.
                //
                // On this box rather than on the layer inside it, which is the same rectangle and
                // is this box's only child: a hover icon is only ever readable off the layout node
                // that carries a node's semantics, and the layer carries none — so put on the
                // layer, the one cursor on this screen that is not a control's was the one cursor
                // no test could see.
                .pointerHoverIcon(PointerIcon.Text)
                .gestureAction(
                    label = gridSummary,
                    onClick = { session.openKeyboard() },
                    clickLabel = "Type into this pane",
                    actions = buildList {
                        if (review.active) {
                            add("Leave review" to { review.leave() })
                        } else {
                            add(
                                "Review this pane row by row" to {
                                    session.closeKeyboard()
                                    review.enter(reviewSurface())
                                },
                            )
                        }
                        if (transcript) add("Open the Conversation view" to { io.show(PaneView.Conversation) })
                    },
                )
                // The wheel stays live under a sheet. It consumes nothing but a scroll, so it
                // cannot steal the tap the scrim needs — and ctrl+wheel while the zoom sheet is
                // open is the sheet's own readout moving, which is the point of having it there.
                .pointerInput(pane.id) { terminalWheel(view, probe, { presetsNow }, { toPane }) }
                // A right-click over the text, which is the one surface on this screen that had
                // no menu at all. On the **Main** pass and only on an unconsumed press, which is
                // what keeps it out of a mosaic: `Modifier.paneActions` on a cell runs on the
                // Initial pass and consumes, so inside a mosaic the cell's own sheet still wins
                // and the grid never sees the gesture.
                //
                // The raw event rather than `awaitFirstDown`, for `paneActions`' reason: on skiko
                // a first down refers to the primary button alone and never returns for a press
                // carrying the second one.
                .pointerInput(pane.id) {
                    awaitEachGesture {
                        val event = awaitPointerEvent()
                        if (event.type != PointerEventType.Press) return@awaitEachGesture
                        if (event.changes.any { it.isConsumed }) return@awaitEachGesture
                        if (!event.buttons.isSecondaryPressed) return@awaitEachGesture
                        event.changes.forEach { it.consume() }
                        view.aimOff()
                        view.menuAt = event.changes.first().position
                    }
                }
                // The touch detector does not. A sheet over this surface is modal, and the grid's
                // detector consumes the release — so leaving *it* live is what let a tap meant for
                // the scrim raise the keyboard instead of closing the sheet.
                .then(
                    if (view.sheetOpen || view.menuAt != null || session.confirm.held != null) {
                        Modifier
                    } else {
                        Modifier.pointerInput(pane.id) {
                            terminalGestures(session, { presetsNow }, { stageNow }, probe, logical, { toPane }) { at, by -> onTap(at, by) }
                        }
                    },
                ),
        ) {
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer {
                        scaleX = view.layerScale
                        scaleY = view.layerScale
                        translationX = view.layerTx
                        translationY = view.layerTy
                        transformOrigin = TransformOrigin(0f, 0f)
                    }
                    .drawBehind {
                        session.paints++
                        pane.gridRevision
                        pane.pictures.revision
                        styles.sync(pane.styles)
                        val caret = session.echo.caret(pane.cursor)
                        renderer.draw(
                            scope = this,
                            rows = rows,
                            styles = styles,
                            cellWidth = metrics.width,
                            cellHeight = metrics.height,
                            originX = geometry.originX,
                            originY = geometry.originY,
                            cursorCol = caret.col,
                            cursorRow = caret.row,
                            cursorOn = cursorOn && pane.cursor.visible,
                            selection = view.selection,
                            selectionWash = palette.selectionWash,
                            linkInk = palette.linkInk,
                            echo = session.echo,
                            pictures = pane.pictures,
                        )
                        if (review.active) {
                            val top = geometry.originY + review.row * metrics.height
                            drawRect(
                                tokens.color.accentSoft,
                                topLeft = Offset(0f, top),
                                size = androidx.compose.ui.geometry.Size(size.width, metrics.height),
                            )
                        }
                        // What was hit, marked where it is. Without it the affordance names a path
                        // and the screen holds forty of them. A wash the text still reads through
                        // and a rule under it: `accentSoft` is opaque in half the themes and this
                        // is drawn over the glyphs, not behind them.
                        view.targetSpan?.let { span ->
                            for (row in span.start.row..span.end.row) {
                                val cells = span.span(row, cols) ?: continue
                                val left = geometry.originX + cells.first * metrics.width
                                val top = geometry.originY + row * metrics.height
                                val wide = (cells.last - cells.first + 1) * metrics.width
                                drawRect(
                                    tokens.color.accent.copy(alpha = TARGET_WASH),
                                    topLeft = Offset(left, top),
                                    size = androidx.compose.ui.geometry.Size(wide, metrics.height),
                                )
                                drawRect(
                                    tokens.color.accent,
                                    topLeft = Offset(left, top + metrics.height - TARGET_RULE),
                                    size = androidx.compose.ui.geometry.Size(wide, TARGET_RULE),
                                )
                            }
                        }
                        if (pane.stale) drawRect(tokens.color.bg.copy(alpha = 0.45f), size = size)
                    },
            )
        }

        // A one-dp strip carrying the cursor line: nothing to look at, and the only thing on this
        // surface a screen reader can follow as the pane writes.
        if (!review.active) {
            Box(
                Modifier
                    .align(Alignment.TopStart)
                    .fillMaxWidth()
                    .height(1.dp)
                    .announce(spokenLine),
            )
        }

        // Where the record stops, laid out at the top of the scrollable surface so it is seen by
        // scrolling to it rather than worn as a badge.
        if (edgeLabel != null) {
            HistoryEdgeMark(
                label = edgeLabel,
                spoken = historyEdgeSpoken(reviewSurface()),
                broken = historyWarning(reviewSurface()) != null,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .layout { measurable, constraints ->
                        val placeable = measurable.measure(constraints)
                        layout(placeable.width, placeable.height) {
                            placeable.place(IntOffset(0, geometry.edgeTop.toInt()))
                        }
                    },
            )
        }

        // Stood down while a sheet is up, and the web is why. The wasm actual reclaims DOM focus
        // whenever anything loses it and stands down only for an `INPUT`, a `TEXTAREA` or something
        // contenteditable — and Compose renders into a `<canvas>`, which is none of those. So the
        // offscreen div took the focus straight back off the sheet every time and `preventDefault`ed
        // Escape and every ctrl chord into the shell, and no key ever reached the sheet at all.
        // `Modifier.modal`'s Escape-to-dismiss could not work in a browser while this was ungated.
        ImeDismissal(session)
        PaneTextInput(
            session = session,
            sink = sink,
            enabled = !io.readOnly && !covered,
            onChord = { chord ->
                when (chord) {
                    PaneChord.Copy -> copySelection()
                    PaneChord.Paste -> pasteIntoPane?.invoke()
                }
            },
            modifier = Modifier.align(Alignment.BottomStart).size(1.dp),
            takesPictures = info?.agent != null,
        )

        val window = columnWindow(view.panX, stage.width, cols, metrics.width)

        Column(
            Modifier
                .align(Alignment.BottomStart)
                .fillMaxWidth()
                .absolutePadding(
                    left = safe.left,
                    right = safe.right,
                    bottom = with(density) { chromeBottom.toDp() },
                )
                // Inside the padding on purpose: the paint already insets for the chrome this
                // stands off, and measuring the padded node would count that chrome twice.
                .onSizeChanged { session.indicatorHeight = it.height.toFloat() }
                .testTag(BOTTOM_CHROME_TAG),
        ) {
            if (review.active) {
                ReviewStrip(
                    review = review,
                    total = rows.total,
                    warning = historyWarning(reviewSurface()),
                    onMove = { review.step(reviewSurface(), it) },
                    onLeave = { review.leave() },
                )
            }
            HandoverLine(session.handover, info?.agent)
        }

        // Floats rather than standing in the column above, which is counted in the fit; the room
        // it needs is `stage`'s.
        val barBottom = with(density) { (chromeBottom + session.indicatorHeight).toDp() }
        if (window.columnsOff) {
            ColumnIndicator(
                window = window,
                onOpen = { view.sheetOpen = true },
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .absolutePadding(bottom = barBottom)
                    .onSizeChanged { session.columnBarHeight = it.height.toFloat() },
            )
        }

        // Over the history the reader has scrolled into, never counted in the stage: room made for
        // it would move the rows it counts, and the chip would flip itself at a row back.
        val back = rowsBack(view, metrics.height)
        if (back > 0 && !review.active) {
            val overBar = if (window.columnsOff) with(density) { session.columnBarHeight.toDp() } else 0.dp
            RowsBackChip(
                rowsBack = back,
                onJump = {
                    view.followAgain()
                    view.reanchor()
                },
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .absolutePadding(right = safe.right + 12.dp, bottom = barBottom + overBar + 8.dp),
            )
        }

        LaunchedEffect(session.asked) {
            when (session.asked) {
                PaneTool.Review -> {
                    session.closeKeyboard()
                    review.enter(reviewSurface())
                }

                PaneTool.Attach -> if (session.attachable) {
                    scope.launch {
                        val picked = pickFile() ?: return@launch
                        session.handover = Handover.Going(handoverName(picked))
                        session.handover = handoverOf(pane, io, picked)
                    }
                }

                null -> return@LaunchedEffect
            }
            session.asked = null
        }

        view.selection?.let { selection ->
            SelectionLayer(
                selection = selection,
                originX = geometry.originX,
                originY = geometry.originY,
                cellWidth = metrics.width,
                cellHeight = metrics.height,
                accent = tokens.color.accent,
                view = view,
                probe = probe,
                onCopy = { copySelection() },
                onPaste = pasteIntoPane,
                onBlock = {
                    view.blockSelect = !view.blockSelect
                    view.selection = selection.copy(block = view.blockSelect)
                },
                block = view.blockSelect,
                visibleTop = stage.insetTop,
                visibleBottom = stage.contentBottom,
            )
        }

        view.menuAt?.let { at ->
            GridMenu(
                at = at,
                onCopy = if (view.selection == null) null else ({ copySelection() }),
                onPaste = pasteIntoPane,
                onSelectAll = {
                    view.selection = Selection(
                        GridPoint(0, 0),
                        GridPoint((rows.total - 1).coerceAtLeast(0), (cols - 1).coerceAtLeast(0)),
                        view.blockSelect,
                    )
                },
                onDismiss = { view.menuAt = null },
            )
        }

        view.target?.let { target ->
            val act = {
                when {
                    !target.opens -> copyText(target.text)
                    target.kind == TargetKind.File -> openPlace(filePlace(pane.id, target.text, target.lookup))
                    else -> uris.openUri(target.text)
                }
                view.aimOff()
            }
            // Every target the act does something *else* with can also just be copied — the
            // operator asked for the path rather than the file behind it. A target that does not
            // open is not offered one because copying is already what its act does, and two
            // controls with the same label is one nobody can name.
            val copy = if (!target.opens) {
                null
            } else {
                {
                    copyText(target.text)
                    view.aimOff()
                }
            }
            val anchor = view.targetAt
            // By form factor, not by platform. A desk clicks a path at the top of a nine-hundred
            // pixel pane and the bottom of the screen is nowhere near it; a phone has no room to
            // put a card beside the tap without putting it under the thumb that made it, and its
            // bottom edge is a finger's travel away rather than a mouse's. `Breakpoint.Desktop` is
            // already the line between the two — a phone in landscape is not one of them.
            if (breakpoint == Breakpoint.Desktop && anchor != null) {
                TargetCard(
                    target = target,
                    at = Offset(
                        anchor.x - CARD_NUDGE,
                        max(anchor.y + metrics.height, with(density) { chromeTop.toPx() }),
                    ),
                    onAct = act,
                    onDismiss = { view.aimOff() },
                    onCopy = copy,
                    onStep = { view.aim(it, anchor) },
                    steps = view.aimed,
                )
            } else {
                TargetStrip(
                    target = target,
                    onAct = act,
                    onDismiss = { view.aimOff() },
                    onCopy = copy,
                    onStep = { view.aim(it, anchor) },
                    steps = view.aimed,
                    modifier = Modifier
                        .align(Alignment.BottomStart)
                        .padding(bottom = with(density) { (chromeBottom + session.indicatorHeight).toDp() }),
                )
            }
        }

        session.confirm.held?.let { held ->
            ConfirmSheet(
                held = held,
                onRun = {
                    sink.confirmed(held.payload)
                    session.confirm.held = null
                },
                onEdit = { session.confirm.held = null },
                onMute = {
                    session.confirm.local = false
                    io.send(ClientMsg.SetPrefs(pane.id, mapOf("confirm" to "off")))
                    sink.confirmed(held.payload)
                    session.confirm.held = null
                },
                modifier = if (breakpoint == Breakpoint.Desktop) {
                    Modifier.align(Alignment.Center).widthIn(max = DESK_SHEET_WIDTH)
                } else {
                    Modifier
                        .align(Alignment.BottomStart)
                        .padding(bottom = with(density) { session.keyRowHeight.toDp() })
                },
                wide = breakpoint == Breakpoint.Desktop,
            )
        }

        if (view.sheetOpen) {
            ZoomSheet(
                presets = presets,
                zoom = view.displayZoom,
                window = window,
                totalRows = rows.total,
                visibleRows = visibleRows,
                historyNote = historyWarning(reviewSurface()),
                remembered = view.remembered,
                followCursor = view.followCursor,
                confirmRisky = guard.wanted(),
                onZoom = { view.setZoom(it, presets) },
                onRemember = { view.remembered = it },
                onFollow = { view.followCursor = it },
                onConfirmRisky = { on ->
                    session.confirm.local = on
                    io.send(ClientMsg.SetPrefs(pane.id, mapOf("confirm" to if (on) "on" else "off")))
                },
                // Hidden on a read-only device rather than disabled, which is `ManageLayer`'s rule
                // for everything `manage` can reach.
                sizing = if (io.readOnly) {
                    null
                } else {
                    PaneSizing(
                        cols = paneInfo?.cols ?: cols,
                        rows = rows.liveRows,
                        viewCols = viewCols,
                        viewRows = viewRows,
                        held = view.sizeHeld,
                        matching = matching,
                        canMatch = (roomToMatch || io.growsPanes) && !ownPane,
                        grows = grow,
                        reflow = paneInfo?.takeIf { it.isNative && !LocalMosaicCell.current }?.let { info ->
                            Reflowing(
                                on = reflowTo != null,
                                note = reflowTo?.let { reflowNote(pane.reflow, it, info.cols ?: cols) },
                                onChange = { on ->
                                    view.reflowView = on
                                    io.send(ClientMsg.SetPrefs(pane.id, mapOf("reflow" to if (on) "on" else "off")))
                                },
                            )
                        },
                    )
                },
                onResize = { c, r ->
                    io.send(
                        ClientMsg.Manage(
                            ManageOp.PaneSize(
                                at = pane.id,
                                cols = c,
                                rows = r,
                                mode = if (view.sizeHeld) SizeMode.Hold else SizeMode.Once,
                            ),
                        ),
                    )
                },
                onMatchView = { on ->
                    view.matchView = on
                    io.send(ClientMsg.SetPrefs(pane.id, mapOf("match" to if (on) "on" else "off")))
                    // Claiming stays `MatchTheView`'s: it is the one place that knows the size.
                    // Letting go does not, because the two releases are different events — this
                    // one is the operator answering about this pane and is owed it back now,
                    // where a view ending is given the linger a pane switch needs. The session
                    // lets go of nothing it is not holding, so an untick before any claim is
                    // silent rather than a release of somebody else's hold.
                    if (!on) io.releaseMatch(pane.id, linger = false)
                },
                onHoldSize = { on ->
                    view.sizeHeld = on
                    // Ticking it off is the release. Ticking it on claims nothing by itself — the
                    // next resize is what takes the PTY, so the toggle is a choice about how the
                    // next one behaves rather than an action of its own.
                    if (!on) io.send(ClientMsg.Manage(ManageOp.PaneSize(pane.id, mode = SizeMode.Release)))
                },
                onDismiss = {
                    view.sheetOpen = false
                    // A hold outlives the panel only by mistake. The node releases at its own
                    // deadline regardless, but that is the backstop and this is the ordinary path.
                    if (view.sizeHeld) {
                        view.sizeHeld = false
                        io.send(ClientMsg.Manage(ManageOp.PaneSize(pane.id, mode = SizeMode.Release)))
                    }
                },
                // The same two numbers the grid is painted between, handed to the sheet as its
                // box. Standing it off the key row alone left it free to grow up under the pane
                // header, which is where a third of it went; and `chromeBottom` rather than the
                // key row is what also holds it off the gesture handle on a layout that has no key
                // row.
                modifier = Modifier
                    .align(if (breakpoint == Breakpoint.Desktop) Alignment.Center else Alignment.BottomStart)
                    .absolutePadding(
                        left = safe.left,
                        right = safe.right,
                        top = chromeTop,
                        bottom = with(density) { chromeBottom.toDp() },
                    )
                    .let { if (breakpoint == Breakpoint.Desktop) it.widthIn(max = DESK_SHEET_WIDTH) else it },
            )
        }
    }
}

private fun formatZoom(value: Float): String {
    val hundredths = (value * 100f + 0.5f).toInt()
    return "${hundredths / 100}.${(hundredths % 100).toString().padStart(2, '0')}"
}
