package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.LocalHeldBytes
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Landing
import dev.kampr.shared.model.PLACED_ANSWER_WAIT_MS
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.model.UNSEEN_AFTER_MS
import dev.kampr.shared.model.newSendId
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.platform.LocalDropArea
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.platform.PastedFiles
import dev.kampr.shared.platform.dropArea
import dev.kampr.shared.platform.filePickAvailable
import dev.kampr.shared.platform.pickFile
import dev.kampr.shared.platform.rememberDropArea
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CommandHook
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalMosaicCell
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.OnTyped
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.QuietAction
import dev.kampr.shared.ui.Surface
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.answering
import dev.kampr.shared.ui.breakpointOf
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.edgeBottom
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.readingOrder
import dev.kampr.shared.ui.rememberPaneClock
import dev.kampr.shared.ui.touchTarget
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Reply
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.canAttach
import dev.kampr.shared.wire.canQueue
import dev.kampr.shared.wire.canSendNow
import dev.kampr.shared.wire.canUnqueue
import dev.kampr.shared.wire.isPast
import dev.kampr.shared.wire.talks
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

// Compose can aim a lazy list at an item's *top* and at nothing else, so a transcript that ends
// on a long answer opened at the start of that answer — which read as "somewhere above the
// bottom", by however tall the newest message happened to be, or as the top outright when the
// newest message was the whole screen. An offset past the end of any item is measured against the
// end of the list, which is the only thing that means "the bottom" here.
private const val END_OF_THE_ITEM = Int.MAX_VALUE

// How long the typing has to stop before the node is asked. Short enough that the count arrives
// while the reader is still looking at the word they typed.
private const val ASK_AFTER_MS = 260L

// Pages one press may spend walking backwards to a hit, and how long any one of them is waited
// for. Forty turns a page, so this reaches about a thousand turns back — past the deepest
// transcript measured on the operator's own machine (1053 turns) and still a bounded walk.
private const val MOST_PAGES_TO_REACH = 26
private const val PAGE_WITHIN_MS = 6_000L

private const val UNANSWERED_AFTER_MS = 8_000L

// Of the transcript's box, what the question card may cover.
private const val OVERLAY_SHARE = 0.65f

// Of the pane, what the open activity may take.
private const val ACTIVITY_SHARE = 0.4f
private const val ACTIVITY_SHARE_ASKED = 0.25f
private val ACTIVITY_FROM = 240.dp
private val CONTEXT_WORDED_FROM = 600.dp

// The turn a reader was looking at when an older page was asked for, and how far below the top of
// the list it stood.
private class Holding(val cursor: String, val turn: String, val offset: Int)

// A reply's head row holds none of its turns, so the first row on screen that does is the anchor.
private fun holdingOf(list: LazyListState, rows: List<TranscriptRow>, leading: Int, cursor: String): Holding? = list.layoutInfo.visibleItemsInfo.firstNotNullOfOrNull { item ->
    rows.getOrNull(item.index - leading)?.turns?.firstOrNull()?.let { Holding(cursor, it.id, item.offset) }
}

@Composable
fun ConversationView(
    pane: PaneState,
    info: PaneInfo?,
    modifier: Modifier = Modifier,
    search: TranscriptSearch = remember(pane.id) { TranscriptSearch() },
    // Injected only so an artboard can be drawn against a fixed one — a picture whose stopwatch
    // reads the real clock is a different picture every time it is rendered.
    clock: () -> Double = ::wallClockMillis,
) {
    // A host hands the next pane to the slot the last one was in (the desktop's pane screen, a
    // tab), and the reply box's buffer remembered here went with it: one pane's half-written
    // reply sat in the next one's box.
    key(pane.id) { PaneConversation(pane, info, modifier, clock, search) }
}

@Composable
private fun PaneConversation(pane: PaneState, info: PaneInfo?, modifier: Modifier, clock: () -> Double, search: TranscriptSearch) {
    val tokens = Kampr.tokens
    val io = LocalPaneIo.current

    // `converses` is the node saying it serves this harness's transcripts at all; `hasConversation`
    // is whether it has read one yet. An agent that was launched a moment ago and has not been
    // prompted answers yes and no, and reading only the second told the operator this node had no
    // adapter for the harness — under a tab that is only there because it has one. Nothing needs
    // passing through and reattaching: a reply is a write to the pane's own PTY, and the transcript
    // catches up the moment the harness writes its first record.
    if (info != null && !info.talks) {
        AbsentConversation(info, modifier) { io.show(PaneView.Terminal) }
        return
    }

    // A live preview is withdrawn by arriving again with no blocks, so an empty turn is a turn
    // that is no longer there.
    //
    // The seam's live edge goes after every record: the message being written is what the pane is
    // doing now, and it carries the live turn's id, which the transcript's own `Reply` already
    // reads for the working line.
    //
    // The queue goes on the very end, after the turn in flight: the harness takes none of it until
    // that turn is done, so drawn above it the queue read as already answered.
    val turns = remember(pane.convoRevision) {
        withLiveEdge(pane.turns.filter { it.isVisible() }, pane.live) + queuedTurns(pane.facets)
    }
    var query by remember { mutableStateOf("") }
    // A mosaic's other cells are refused input, and a key is for the one in focus.
    CommandHook("pane.find", enabled = !LocalMosaicCell.current || !io.readOnly) { search.open = true }
    DisposableEffect(search) {
        search.onScreen++
        onDispose { search.onScreen-- }
    }
    // Which match the search is standing on, held as the **turn** rather than as an index: a page
    // of older turns arriving puts matches above the reader, and an index would quietly become a
    // different hit under them.
    var standingOn by remember { mutableStateOf<String?>(null) }
    // The matches on their own, instead of the transcript. Left when the search is closed, because
    // a list of hits for a query nobody is looking for any more is not a view of anything.
    var listing by remember { mutableStateOf(false) }
    LaunchedEffect(search.open) {
        if (!search.open) {
            query = ""
            listing = false
        }
    }
    val expanded = remember { mutableStateListOf<String>() }
    val toggle: (String) -> Unit = { key -> if (key in expanded) expanded.remove(key) else expanded.add(key) }
    // Per pane, and dropped with it: what bounds how many decoded images this client is holding
    // is that leaving the pane lets go of all of them.
    val attachments = rememberAttachmentStore(pane.id)
    val listState = rememberLazyListState()
    // `derivedStateOf` rather than a keyed `remember`: what is put away is a snapshot list, and
    // the rows are a function of it — a collapsed reply is one row where an open one is a dozen.
    val rows by remember(pane.convoRevision, query) {
        derivedStateOf { transcriptRows(turns, query, expanded) }
    }
    // Ticked, and it has to be: the stamps used to be read once per revision, so a transcript
    // nobody was writing kept whatever ages were true when the reader arrived and the newest
    // message read "now" for as long as the pane stayed open. What the stamps carry now is a time
    // of day (#285), which does not move on its own — this is what moves the *bucket* it is drawn
    // in, from a bare clock to a weekday to a date, and what carries the age a zoneless stamp
    // still falls back to. A minute is finer than any of those need.
    val paneClock = rememberPaneClock(clock)
    val now = paneClock.minute
    // The herd's word where the harness publishes one, and the screen's word where it does not:
    // a harness with no detection manifest says `idle` through a whole working turn, and the
    // node reads the state its screen paints into the facet instead.
    val working = (info != null && statusOf(info) == AgentStatus.Working) || pane.facets.status == "busy" || pane.runState == "running"
    val newest = (rows.lastOrNull { it is TranscriptRow.Head } as? TranscriptRow.Head)?.reply
    val tail = newest?.takeIf { working || it.live }
    // What a reader is looking at, when it is not the conversation as it stands. The grid beside
    // this reattaches to a stream the registry held open, so it is current the moment the pane
    // opens; the transcript has to be resolved, folded and paged first, and what is on screen
    // until then is a memory (#393).
    val catchingUp = catchingUp(
        LocalConnectionStatus.current,
        confirmed = pane.convoConfirmed && !pane.stale,
        drawn = rows.isNotEmpty(),
    )
    // The progress line is an item of its own, so the end of the list is one past the last row
    // whenever it is showing — and the end of the list is what "follow the end" aims at. The
    // read-up-to line below it needs no place here: the aim is `Int.MAX_VALUE` into whichever item
    // it names, so it clamps to the foot of the content whatever is standing there.
    val trailing = if (tail == null) 0 else 1
    // The progress line is a piece of the newest reply's box, and it is at the foot of the
    // transcript rather than at the head of that reply because the transcript follows its own end:
    // the end is where the reader's eye already is, and the head of a reply eleven minutes long is
    // far above the fold, which is the one place a progress line is no use.
    // Under the reply it belongs to, which is above the queue when one is waiting behind it.
    val shown = if (tail == null) {
        rows
    } else {
        val queue = rows.indexOfFirst { it is TranscriptRow.Ask && isQueued(it.turn) }.takeIf { it >= 0 } ?: rows.size
        rows.take(queue) + TranscriptRow.Working(tail) + rows.drop(queue)
    }
    val stamps = remember(shown, now) { stepStamps(shown, now) }
    // **The search is the node's where the node can answer it.** This client holds the page the
    // conversation opened on and whatever the reader has paged back to, so its own count is short
    // by however much of the session nobody has asked for — and it cannot know by how much. The
    // node holds the whole folded transcript; `convo.find` is that question, and it is offered
    // only where the greeting promised an answer.
    //
    // Matched on the query as well as the pane, so what is on screen is never a count from a
    // search the reader has since typed past.
    val whole = pane.convoFound?.takeIf { it.pane == pane.id && it.query == query && query.length >= 2 }
    // Opened on a turn found from outside this conversation: its search, standing on that turn.
    var landed by remember { mutableStateOf<Landing?>(null) }
    LaunchedEffect(pane.landing) {
        val landing = pane.landing ?: return@LaunchedEffect
        pane.landing = null
        landed = landing
        search.open = true
        query = landing.query
        standingOn = landing.turn
    }
    val results = remember(whole, rows, query, landed) { resultsOf(whole, rows, query).landing(landed, query) }
    // **The search starts on the match nearest the end the reader is standing at, which is the
    // newest.** A transcript is read from its end, so the first thing a search should show is the
    // last time the word was said — starting at the oldest match means a walk backwards through
    // the whole session before the reader has asked for anything.
    LaunchedEffect(results) {
        if (results.none { it.turn == standingOn }) standingOn = results.lastOrNull()?.turn
    }
    val focus = results.indexOfFirst { it.turn == standingOn }
    // **`more` is this client's memory and `has_conversation` is the node's answer, and the offer
    // needs both.** The cursor and `more` a page was read under outlive the transcript they came
    // from: an agent quit and started again in the same terminal names no session until it writes
    // its marker (#259, #311), so for that window the node has nothing to resolve and no
    // withdrawal to send — it cannot yet say which session the pane moved to, only that there is
    // no transcript on it. `has_conversation` is exactly that statement, and it is defined as
    // whether `convo.load` will answer with anything. Offering to page across it put a press on
    // the screen the node had already said it would refuse, and drew the refusal over the
    // conversation: *"other times it shows a 404 ... recovers when session started properly"*.
    // `convoConfirmed` is the same refusal from a reopened pane: the node pages nothing until the
    // new pump's first tick, and that tick's page is what sets it.
    val pageable = pane.convoMore && info?.hasConversation != false && pane.convoConfirmed
    val leading = if (pageable) 1 else 0

    val scope = rememberCoroutineScope()
    val sending = pane.sends.all
    // *Not now* is this client's alone and lasts until the conversation is opened again (W11).
    var notNow by remember(pane.id) { mutableStateOf(false) }
    val hooksOffer = pane.hooks.offered(io.readOnly)?.takeIf { !notNow }

    // The sheets the pane's own pieces open: the session (billing, limits, controls, actions)
    // and a task's live output. Both are the source's descriptions, so both are offered only
    // where the source has given something to show.
    var sessionOpen by remember(pane.id) { mutableStateOf(false) }
    var usageOpen by remember(pane.id) { mutableStateOf(false) }
    var sessionFocus by remember(pane.id) { mutableStateOf<String?>(null) }
    var taskSheet by remember(pane.id) { mutableStateOf<Task?>(null) }
    // The breakpoint a sheet is drawn at: the sheet sizes itself by it, and the pane is the one
    // screen that is not given one, so it measures its own box.
    var breakpoint by remember { mutableStateOf(Breakpoint.Portrait) }

    // Whether the keys left: a write with no socket to go down is dropped rather than queued, and
    // the pane counts it, so the count moving is the whole of the answer.
    fun say(text: String, id: String): Boolean {
        val before = pane.undelivered
        val keys = pane.mirror.submit(text)
        keys.forEachIndexed { at, key -> io.send(ClientMsg.InputText(pane.id, key, id = id.takeIf { at == keys.lastIndex && info.paints })) }
        return pane.undelivered == before
    }

    // A source that can take a message back is told the message whole, under an id it can be named
    // by, and whether it waits behind the turn in flight; it has no keys to type.
    val queuing = "next".takeIf { pane.runState == "running" && pane.abilities.canQueue }
    fun tell(text: String, id: String, queue: String? = queuing): Boolean {
        val before = pane.undelivered
        io.send(ClientMsg.InputText(pane.id, text, id = id, queue = queue))
        return pane.undelivered == before
    }
    // Timed from the send rather than from this composition, so looking at the terminal for a
    // while neither restarts the window nor loses it.
    for (send in sending) {
        key(send.id) {
            // One waiting behind a turn is the source's to keep: it is heard when the turn is done.
            val waits = pane.abilities.canUnqueue && pane.runState == "running"
            LaunchedEffect(send.state, send.at, waits) {
                when (send.state) {
                    PendingSend.State.Sending, PendingSend.State.Queued -> if (!waits) {
                        delay((send.at + UNSEEN_AFTER_MS - clock()).toLong().coerceAtLeast(0))
                        pane.sends.unseen(send.id)
                    }

                    // From when it is seen heard rather than from the send: a reply queued behind
                    // a long turn is heard long after it left. A reply to it retires it sooner.
                    PendingSend.State.Delivered -> {
                        delay(UNSEEN_AFTER_MS)
                        pane.sends.expired(send.id)
                    }

                    PendingSend.State.Kept -> if (!waits) {
                        delay(UNSEEN_AFTER_MS)
                        pane.sends.expired(send.id)
                    }

                    PendingSend.State.Withdrawing -> {
                        delay(UNANSWERED_AFTER_MS)
                        pane.sends.unwithdrawn(send.id, "no answer, so it may still be read")
                    }

                    else -> Unit
                }
            }
        }
    }
    for (file in pane.files.all.filter { it.inline && it.state == PendingFile.State.Sending && !it.uploading }) {
        key(file.id) {
            LaunchedEffect(Unit) {
                val since = pane.files.waiting(file.id, clock()) ?: return@LaunchedEffect
                delay((since + PLACED_ANSWER_WAIT_MS - clock()).toLong().coerceAtLeast(0))
                pane.files.unanswered(file.id)
            }
        }
    }
    val pasted = pane.mirror.pasted
    LaunchedEffect(pane.id, pasted) { pane.files.keepPlaced(pasted) }
    // A stack, not a flag: `depth` says a launched conversation can launch one of its own, so
    // going in twice and coming back once has to mean something. Dropped with the pane.
    val opened = remember(pane.id) { mutableStateListOf<Block.Sub>() }
    // The attach button's path, reached by the gesture a desk actually uses. A clipboard with no
    // file on it never gets here, so pasting words into the reply box is untouched.
    // A digit answers a dialog (#413, #421, #487), so a question standing on the pane is a box
    // nothing is typed into; the words wait in the reply box.
    val mirroring = !io.readOnly &&
        answering(LocalConnectionStatus.current, pane.undelivered).enabled &&
        pane.pending?.question == null
    val typing by rememberUpdatedState(mirroring)
    // A worker's box takes no files, and one pasted into it is not the pane's own.
    val dropped = LocalDropArea.current ?: rememberDropArea()
    val covered = LocalCovered.current || sessionOpen || usageOpen || taskSheet != null || opened.isNotEmpty()
    PastedFiles(!io.readOnly, covered, dropped, io.takesDrops) { picked -> attach(pane, io, picked, typing) }
    val held = LocalHeldBytes.current
    val openPlace = LocalOpenPlace.current

    // Asked as the reader types rather than on a submit key, because the answer is what the
    // counter says and a counter that waits for Enter is a counter that is wrong while it waits.
    // Debounced because the node's walk is not free — 6-9 ms on a long session and 28 ms for a
    // query that is not in it, with the pane's conversation lock held (#541) — and because a frame
    // per keystroke is still a frame per keystroke on a phone link.
    LaunchedEffect(pane.id, query, io.searchesTranscript, pane.convoConfirmed) {
        if (!io.searchesTranscript || query.length < 2 || !pane.convoConfirmed) return@LaunchedEffect
        delay(ASK_AFTER_MS)
        io.send(ClientMsg.ConvoFind(pane.id, query))
    }

    // The same question, one model down: what the source suggests for the line being typed.
    // Debounced for the reason the search is, and asked only where the source declared the word
    // that completes — a `/` on a source without `slash` is a word, and a frame asked for it
    // would be a frame nothing answers.
    LaunchedEffect(pane.id, pane.draft, io.readOnly) {
        if (io.readOnly) return@LaunchedEffect
        val ask = suggestQuery(pane.draft, pane.abilities) ?: return@LaunchedEffect
        delay(ASK_AFTER_MS)
        io.send(ClientMsg.ConvoSuggest(pane.id, ask.first, ask.second))
    }

    // Paging backwards is the whole point of the opaque cursor: ask once per cursor, and let the
    // node decide there is nothing older by clearing `more`.
    var asked by remember { mutableStateOf<String?>(null) }
    val offering by rememberUpdatedState(pageable)
    // **A page lands under the reader, not on them.** The list anchors on its first item, and near
    // the top that is the "loading earlier turns" row or a reply whose key changes once its earlier
    // steps arrive, so the list stayed at the top, asked for the next page there, and went on to
    // the start of the session. The turn the reader was looking at is held where it was instead,
    // and nothing more is asked until it is.
    var holding by remember(pane.id) { mutableStateOf<Holding?>(null) }
    var landing by remember(pane.id) { mutableStateOf(false) }
    // Read together, so a list already at the top asks the moment paging is on offer, not at the
    // reader's next scroll.
    LaunchedEffect(pane.id) {
        snapshotFlow { listOf(listState.firstVisibleItemIndex, offering, pane.convoCursor, landing, holding) }.collect {
            val cursor = pane.convoCursor
            val settled = !landing && holding == null
            if (listState.firstVisibleItemIndex <= 1 && offering && cursor != null && cursor != asked && settled) {
                asked = cursor
                io.send(ClientMsg.ConvoLoad(pane.id, cursor))
            }
        }
    }

    // Whether the reader is still standing on the end, which only the reader can give up: they
    // scroll back and it is theirs to keep, they return to the end and the transcript has it
    // again. Read off `lastScrolledBackward` rather than off `isScrollInProgress`, because the
    // list is scrolled forward for reasons that are not the reader — a control near the bottom
    // edge bringing itself into view is one — and being carried towards the end is not the same
    // as choosing to leave it.
    //
    // The jump to the end is a `scrollToItem`, which the list does not count as a scroll forward, so
    // its last scroll is still the reader's old one until they go back again.
    var following by remember(pane.id) { mutableStateOf(true) }
    var jumped by remember(pane.id) { mutableStateOf(false) }
    LaunchedEffect(listState) {
        var was = 0 to 0
        snapshotFlow { listState.firstVisibleItemIndex to listState.firstVisibleItemScrollOffset }.collect { at ->
            val wentBack = at.first < was.first || (at.first == was.first && at.second < was.second)
            was = at
            if (wentBack && listState.canScrollForward) jumped = false
        }
    }
    LaunchedEffect(listState) {
        snapshotFlow { (listState.lastScrolledBackward && !jumped) to listState.canScrollForward }
            .collect { (backward, below) ->
                following = when {
                    !below -> true
                    backward -> false
                    else -> following
                }
            }
    }

    // **A hit is a turn id, not a row.** The node's matches name turns this client may not hold,
    // and a row index would mean nothing until it did — so the aim is resolved against whatever
    // rows exist now, and becomes reachable the moment the page holding it arrives.
    val standing = results.getOrNull(focus)
    val aimAt = remember(rows, standing) {
        standing?.turn?.let { id -> rows.indexOfFirst { row -> row.turns.any { it.id == id } } }?.takeIf { it >= 0 }
    }
    // Aiming at a match is the reader leaving that end on purpose, and the aim has to say so
    // itself: a programmatic aim is not a scroll anything reports, so the transcript went on
    // following its own end and the next thing the node wrote took the match back off the screen
    // — as did the keyboard's arrival, before the reader had seen the first hit at all. What that
    // reads as is a search whose arrows do nothing (#540).
    val stillness = LocalReduceMotion.current
    LaunchedEffect(aimAt) {
        val target = aimAt ?: return@LaunchedEffect
        following = false
        if (stillness) {
            listState.scrollToItem(target + leading)
        } else {
            listState.animateScrollToItem(target + leading)
        }
    }

    // The walk to a hit older than anything this client holds: the same `convo.load` paging the
    // reader does by scrolling to the top, done for them. Bounded three ways — the node saying
    // there is nothing older, a page that never arrives, and a ceiling on how many pages one press
    // may cost — because an unbounded loop here is a client that pages a whole session on a typo.
    //
    // It reads `pane` rather than the composed `rows`, which is a snapshot of the composition that
    // launched this: the turns list is the live one, and it is the only thing that can say whether
    // the page has landed yet.
    var reaching by remember(pane.id) { mutableStateOf(false) }
    LaunchedEffect(standing?.turn) {
        val id = standing?.turn ?: return@LaunchedEffect
        if (pane.turns.any { it.id == id }) return@LaunchedEffect
        reaching = true
        try {
            var pages = 0
            while (pane.turns.none { it.id == id } && offering && pages < MOST_PAGES_TO_REACH) {
                pages++
                val cursor = pane.convoCursor ?: break
                // Kept in step with the scroll-driven paging beside this, which asks once per
                // cursor: two asks for the same page are one wasted frame each way.
                asked = cursor
                val before = pane.convoRevision
                io.send(ClientMsg.ConvoLoad(pane.id, cursor))
                withTimeoutOrNull(PAGE_WITHIN_MS) {
                    snapshotFlow { pane.convoRevision }.first { it != before }
                } ?: break
            }
        } finally {
            reaching = false
        }
    }

    // Taken from every layout while a page is on its way, because the first ask goes before the list
    // has laid anything out, and never from one after it lands, which is the layout being undone.
    // The search's own walk aims at its match instead.
    val showing by rememberUpdatedState(shown)
    LaunchedEffect(pane.id) {
        snapshotFlow { listState.layoutInfo }.collect {
            val cursor = pane.convoCursor ?: return@collect
            if (cursor == asked && !reaching) holdingOf(listState, showing, leading, cursor)?.let { holding = it }
        }
    }
    LaunchedEffect(shown, pane.convoCursor) {
        val held = holding ?: return@LaunchedEffect
        if (pane.convoCursor == held.cursor) return@LaunchedEffect
        landing = true
        holding = null
        val at = shown.indexOfFirst { row -> row.turns.any { it.id == held.turn } }
        if (at >= 0) listState.requestScrollToItem(at + leading, -held.offset)
        // Let go only once the list has been laid out where it was put, or the top it is leaving
        // reads as the reader still standing there.
        repeat(2) { withFrameNanos { } }
        landing = false
    }

    // The transcript follows its own end, and it is aimed at that end again whenever the end can
    // have moved without the reader asking it to. Two things move it, and neither is a count of
    // anything: the node writing — a turn appended, a live answer revised, a page of older turns
    // prepended — and the list's own box changing height. The second is the one every earlier fix
    // missed. It is the *list's* box and not the pane's, because the question card below takes a
    // band off the foot of the list and off nothing else. `PaneScreenMobile` lays the transcript
    // out under a *guessed* chrome height and replaces the guess with the header's own the moment
    // `onGloballyPositioned` reports it, which is after the transcript's first layout; the
    // keyboard then takes the bottom of the window over a quarter of a second. A lazy list
    // anchors on its *first* visible item, so a box that loses height pushes its end below the
    // fold and leaves it there. Measured in the harness: a
    // chrome guess 52 dp short leaves the last line 52 dp below the fold, on every open.
    //
    // Deliberately *not* keyed on how tall the content measures. A tool card unfolding and a
    // picture decoding are the reader's own doing and must leave the transcript where they put it
    // (AttachmentScrollTest), which is why this is keyed on the turns and the box rather than on
    // anything the list reports about its own extent.
    //
    // `requestScrollToItem`, not `scrollToItem`: the suspending one waits for the list's first
    // layout, and a wait that outlives the composition is resumed with nowhere to go — which in
    // this suite surfaces as an uncaught exception charged to whichever test runs next.
    var viewport by remember { mutableStateOf(0) }
    // A plan is read from its top, where following the end would open a long one on its last line.
    // Aimed there again as the card under it measures itself, until the reader scrolls: from then on
    // their place in it is theirs. `requestScrollToItem` is not a scroll in progress.
    val plan = remember(pane.pending, turns) { standingPlan(pane.pending, turns) }
    var planTouched by remember(pane.id, plan) { mutableStateOf(false) }
    LaunchedEffect(listState, plan) {
        snapshotFlow { listState.isScrollInProgress }.collect { if (it) planTouched = true }
    }
    LaunchedEffect(turns, viewport, trailing, sending.size, hooksOffer != null, plan) {
        if (!following || (rows.isEmpty() && sending.isEmpty() && plan == null)) return@LaunchedEffect
        if (plan == null) {
            listState.requestScrollToItem(rows.lastIndex + leading + trailing + sending.size, END_OF_THE_ITEM)
        } else if (!planTouched) {
            listState.requestScrollToItem(rows.size + leading + trailing)
        }
    }

    // The question card floats over the foot of the transcript rather than standing in the column
    // with it, because the column is where the reply box is measured and a rotated phone with the
    // keys up has no room to spend on a card there (commit cca3022, ComposerInsetTest). An
    // overlay that takes nothing back occludes instead: the transcript scrolled under it and the
    // card sliced through whatever line was behind its edge. So the transcript is handed that
    // much of its own box, which both reserves the band and clips it — measured, never named,
    // because the card wraps onto a different number of rows for every question it carries.
    val question = if (io.readOnly) null else pane.pending?.takeIf { it.question != null }
    LaunchedEffect(question?.id, question?.question) {
        if (question != null) {
            expanded.remove(ACTIVITY_OPEN)
        }
    }
    // Keyed on the rows, and it has to be: a `remember` that outlives them closes over the list it
    // was created with, and on a real open that list is the empty one the screen composes before
    // the transcript arrives. The bar then had nothing to name for the life of the pane, while
    // three harness tests that handed the view a finished transcript all said it worked.
    val pinned by remember(shown, leading) { derivedStateOf { pinnedBlock(listState, shown, leading) } }
    var strip by remember { mutableStateOf(0) }
    val foot = if (question == null) 0 else strip
    val density = LocalDensity.current
    // Owed rather than sent while the pane is unconfirmed: the node refuses a sub until its pump
    // has confirmed the transcript the sub is contained in, and a refused ask sets up no follow.
    var owed by remember(pane.id) { mutableStateOf(false) }
    val askSub: (String, String?) -> Unit = { id, before ->
        pane.askSub(id)
        io.send(ClientMsg.ConvoSub(pane.id, id, before))
    }
    val openSub: (Block.Sub) -> Unit = { sub ->
        // Asked for every time it is opened rather than only the first: the file is appended to
        // while the agent runs, and the page is `fresh` by rule, so a second ask is how a running
        // subagent's latest step arrives.
        opened.add(sub)
        if (pane.convoConfirmed) askSub(sub.id, null) else owed = true
    }
    // The task's kind is "agent", which is what every one of these is: the sub's `kind` is the agent
    // type, and the task does not know it.
    val openTask: (Task) -> Unit = { task ->
        if (task.kind == "agent" || task.kind == "worker") openSub(Block.Sub(id = task.id, title = taskLabel(task))) else taskSheet = task
    }
    val sides = LocalSafeArea.current
    // **And again when the socket comes back**, because the follow is per-socket: the node holds
    // it on the pane handle the watch built and a reconnect builds a new one empty. Nothing else
    // re-announced it — a sub is asked for when the reader opens it and never again, and the cached
    // sub survives a reconnect — so the panel kept the turns it had and never took another while
    // the subagent went on working. The conversation around it catching up normally is what made
    // that read as the subagent having stopped rather than as the view being dead.
    val live = LocalConnectionStatus.current is ConnectionStatus.Live
    var wasLive by remember(pane.id) { mutableStateOf(live) }
    LaunchedEffect(live) {
        if (live && !wasLive && opened.isNotEmpty()) owed = true
        wasLive = live
    }
    LaunchedEffect(owed, pane.convoConfirmed) {
        if (!owed || !pane.convoConfirmed) return@LaunchedEffect
        owed = false
        opened.lastOrNull()?.let { askSub(it.id, null) }
    }

    val thinking = rememberThoughtReader(pane.thoughts, pane.id)
    FollowThought(pane.thoughts, rows.size, leading, trailing, sending.size, plan) {
        if (following && plan == null) listState.requestScrollToItem(rows.lastIndex + leading + trailing + sending.size, END_OF_THE_ITEM)
    }

    CompositionLocalProvider(LocalOpenSub provides openSub, LocalThoughts provides thinking) {
        BoxWithConstraints(modifier.dropArea(dropped)) {
            SideEffect { breakpoint = breakpointOf(maxWidth, maxHeight) }
            // The reply box keeps its room over the line above it: a rotated phone with its keys up has
            // none to spare. Beside a question the line has less, so its answers stay on the screen.
            val tall = maxHeight >= ACTIVITY_FROM
            val wide = maxWidth >= CONTEXT_WORDED_FROM
            val activityMax = maxHeight * if (question == null) ACTIVITY_SHARE else ACTIVITY_SHARE_ASKED
            CompositionLocalProvider(LocalTouch provides touchTarget(breakpointOf(maxWidth, maxHeight))) {
                opened.lastOrNull()?.let { sub ->
                    SubConversationView(
                        sub = sub,
                        pane = pane,
                        agent = info?.agent,
                        now = now,
                        onBack = { opened.removeAt(opened.lastIndex) },
                        onOlder = { cursor -> askSub(sub.id, cursor) },
                        modifier = Modifier.fillMaxSize(),
                        clock = clock,
                    )
                    return@CompositionLocalProvider
                }

                ConversationColumn(
                    Modifier.fillMaxSize().background(tokens.color.bg),
                    bar = {
                        // The trouble is under the header and over everything else on the pane: it is
                        // what is happening to the pane right now, and the search bar is what the reader
                        // happened to be doing.
                        TroubleBanner(
                            pane,
                            paneClock,
                            onOpenSession = { sessionOpen = true },
                            onTerminal = { io.show(PaneView.Terminal) },
                        )
                        if (search.open) {
                            SearchBar(
                                query = query,
                                hits = results.size,
                                // Every matching turn the node found, which is not what it listed: the list is
                                // capped so one keystroke cannot become a frame of hundreds. Absent where this
                                // client did the searching, because then there is no wider number to know.
                                total = whole?.total,
                                // The one frame between a result set arriving and the effect above standing on
                                // its newest match has nothing to be on, and a bar that reads "0/2" for it is
                                // a worse lie than one that reads "1/2".
                                focus = focus.coerceAtLeast(0),
                                older = whole == null && pageable,
                                reaching = reaching,
                                listing = listing,
                                onQuery = {
                                    query = it
                                    standingOn = null
                                },
                                onClose = { search.open = false },
                                onStep = { step ->
                                    if (results.isNotEmpty()) {
                                        val from = if (focus >= 0) focus else results.lastIndex
                                        standingOn = results[(from + step + results.size) % results.size].turn
                                    }
                                },
                                onListing = { listing = it },
                            )
                        }

                        // Everything the transcript shows, under one selection: the turns, the prompt the agent
                        // is waiting on, and the line that stands in for both when there is nothing yet. A lazy
                        // list only holds the items it has composed, so a drag reaches as far as the reader has
                        // scrolled and no further — the alternative is laying an unbounded transcript out at once.
                    },
                    transcript = {
                        // The matches instead of the transcript, while the reader asked for that. Outside the
                        // selection container and outside the list below it: it is a list of controls, and a
                        // drag across it is a scroll rather than a copy.
                        if (listing && results.isNotEmpty()) {
                            SearchResults(
                                results = results,
                                focus = focus,
                                query = query,
                                agent = info?.agent,
                                now = now,
                                whole = whole != null,
                                found = whole?.total,
                                onPick = { at ->
                                    standingOn = results[at].turn
                                    listing = false
                                },
                            )
                            return@ConversationColumn
                        }
                        SelectionContainer(Modifier.fillMaxSize()) {
                            BoxWithConstraints(Modifier.fillMaxSize()) {
                                val questionMax = maxHeight * OVERLAY_SHARE
                                if (turns.isEmpty() && sending.isEmpty() && plan == null) {
                                    KText(
                                        if (info?.hasConversation == false) {
                                            "no messages yet \u2014 send one to get started"
                                        } else {
                                            "waiting for the transcript"
                                        },
                                        tokens.type.caption,
                                        tokens.color.mute,
                                        Modifier.align(Alignment.Center),
                                    )
                                }
                                LazyColumn(
                                    state = listState,
                                    modifier = Modifier
                                        .fillMaxSize()
                                        .padding(
                                            bottom = with(density) { foot.toDp() },
                                        )
                                        .onSizeChanged { viewport = it.height },
                                    contentPadding = androidx.compose.foundation.layout.PaddingValues(
                                        start = 16.dp + sides.left,
                                        end = 16.dp + sides.right,
                                        top = 12.dp,
                                        bottom = 16.dp,
                                    ),
                                    // None. A block is one box drawn a piece at a time, and a gap between the
                                    // pieces is a gap in the box — the foot of each block pays the space that
                                    // separates it from the next one, outside its own paint.
                                    verticalArrangement = Arrangement.spacedBy(0.dp),
                                ) {
                                    if (pageable) {
                                        item(key = "older") {
                                            DisableSelection {
                                                Row(
                                                    Modifier.fillMaxWidth().announce("Loading earlier turns").padding(bottom = 2.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                                ) {
                                                    IconGlyph(ConversationIcons.history, 12.dp, tokens.color.mute)
                                                    KText("loading earlier turns", tokens.type.meta, tokens.color.mute)
                                                }
                                            }
                                        }
                                    }
                                    itemsIndexed(shown, key = { _, row -> row.key }) { at, _ ->
                                        TranscriptRowView(
                                            shown, at, stamps.getOrNull(at), query, expanded, toggle,
                                            attachments = attachments, now = now, agent = info?.agent, clock = clock,
                                            onRecall = { recall(pane, io, clock()) }.takeIf { recallable(pane, info?.agent, mirroring) },
                                        )
                                    }
                                    plan?.let { standing ->
                                        item(key = "standing-plan") {
                                            PlanCard(standing, PlanStanding.Waiting, open = true, onToggle = null, query = query, Modifier.padding(bottom = 8.dp))
                                        }
                                    }
                                    items(sending, key = { "sending:${it.id}" }) { send ->
                                        SendingCard(
                                            send,
                                            info?.agent,
                                            now,
                                            attachments,
                                            onResend = {
                                                val left = if (pane.abilities.canUnqueue) tell(send.text, send.id) else say(send.text, send.id)
                                                pane.sends.resent(send.id, pane.turns, pane.facets.queued, left, clock())
                                            },
                                            onDismiss = { pane.sends.dismiss(send.id) },
                                            // The words go back to the box to be edited when the source
                                            // says it has let them go (`convo.input`), and not before: they
                                            // would be in the box and read as well.
                                            onUnqueue = { withdraw(pane, io, send) }.takeIf { withdrawable(pane, io, send) },
                                        )
                                    }
                                    catchingUp?.let { said ->
                                        item(key = "read-up-to") {
                                            DisableSelection { CatchingUpLine(said) }
                                        }
                                    }
                                    // In the list, at its foot, rather than over it: it must never cover the
                                    // question card or the reply box, and on a phone there is no band to spare.
                                    hooksOffer?.let { offer ->
                                        item(key = "claude-hooks") {
                                            DisableSelection {
                                                HooksOffer(
                                                    offer,
                                                    asking = pane.hooks.asking,
                                                    refusal = pane.hooks.refusal,
                                                    onInstall = { mode -> pane.hooks.ask(ManageOp.ClaudeHooksInstall(pane.id, mode), io::send) },
                                                    onNotNow = { notNow = true },
                                                    onDecline = { pane.hooks.ask(ManageOp.ClaudeHooksDecline(pane.id), io::send) },
                                                )
                                            }
                                        }
                                    }
                                }
                                // The header of whatever the reader is standing in the middle of, pinned where
                                // that turn's own header used to be, so putting a long message away never means
                                // scrolling back up to find the chevron that does it.
                                pinned?.let { at ->
                                    PinnedBlockBar(
                                        at,
                                        info?.agent,
                                        now,
                                        onCollapse = collapseKey(at.head)?.let { key ->
                                            {
                                                toggle(key)
                                                scope.launch { listState.scrollToItem(at.index + leading) }
                                            }
                                        },
                                        modifier = Modifier.align(Alignment.TopStart),
                                    )
                                }
                                // Measured, and the list handed that much of its own box: an overlay that takes
                                // nothing back sits on the transcript rather than above it.
                                Column(Modifier.align(Alignment.BottomStart)) {
                                    question?.let {
                                        PendingStrip(
                                            it,
                                            answering = answering(LocalConnectionStatus.current, pane.undelivered),
                                            onAnswer = { key ->
                                                val reply = permissionReply(key).takeIf { _ -> it.kind == null || it.kind == "permission" }
                                                io.send(ClientMsg.Answer(pane.id, key, it.id, reply = reply))
                                            },
                                            onSubmit = { io.send(ClientMsg.AnswerSubmit(pane.id, it.id)) },
                                            byKeys = info.paints,
                                            onWords = { key, words -> io.send(ClientMsg.Answer(pane.id, key, it.id, words)) },
                                            onForm = { values -> io.send(ClientMsg.Answer(pane.id, "1", it.id, reply = Reply.Form(values))) },
                                            agent = info?.agent,
                                            maxHeight = questionMax,
                                            modifier = Modifier.onSizeChanged { size -> strip = size.height }.absolutePadding(left = sides.left, right = sides.right),
                                        )
                                    }
                                }
                                if (!following && rows.isNotEmpty()) {
                                    ToEnd(
                                        {
                                            scope.launch {
                                                listState.scrollToItem(rows.lastIndex + leading + (if (plan == null) 0 else 1 + trailing), END_OF_THE_ITEM)
                                                jumped = true
                                            }
                                        },
                                        Modifier.align(Alignment.BottomEnd).padding(end = 12.dp, bottom = with(density) { foot.toDp() } + 12.dp),
                                    )
                                }
                            }
                        }
                    },
                    composer = composer@{
                        if (info?.isPast == true) {
                            KText("A past conversation: it can be read and searched, not replied to.", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(12.dp), maxLines = 2)
                            return@composer
                        }
                        val answer = answering(LocalConnectionStatus.current, pane.undelivered)
                        val type = { keys: List<String> -> keys.forEach { io.send(ClientMsg.InputText(pane.id, it)) } }
                        // What the operator is completing, where the source completes: a line that starts on
                        // a `/` it declared `slash` for, and a word after a `@` it declared `mention` for.
                        val token = suggestQuery(pane.draft, pane.abilities)
                        val suggestions = pane.suggested
                            .takeIf { token != null && pane.suggestedKind == token.first && pane.suggestedQuery == token.second }
                            .orEmpty()
                        val composerTools = toolsOf(pane)
                        val stoppable = canStop(pane) && !io.readOnly
                        val stop = { io.send(ClientMsg.ConvoSteer(pane.id, "interrupt")) }
                        CommandHook("agent.stop", stoppable && answer.enabled, stop)
                        Column(Modifier.fillMaxWidth()) {
                            SuggestStrip(
                                suggestions,
                                onPick = { s ->
                                    val (kind, _) = token ?: return@SuggestStrip
                                    val label = if (kind == "commands") s.label.removePrefix("/") else s.id
                                    pane.write(
                                        if (kind == "commands") {
                                            "/$label "
                                        } else {
                                            val at = pane.draft.lastIndexOf('@')
                                            pane.draft.substring(0, at + 1) + label
                                        },
                                    )
                                },
                            )
                            Composer(
                                agent = info?.agent,
                                enabled = !io.readOnly,
                                answering = answer,
                                onSend = { text ->
                                    val reply = pane.files.take(text, pane.mirror)
                                    val id = newSendId()
                                    val left = if (pane.abilities.canUnqueue) tell(reply.said, id) else say(reply.said, id)
                                    pane.sends.sent(reply.said, pane.turns, pane.facets.queued, left, clock(), id, text, reply.files)
                                },
                                // While a turn runs, a send on a source that queues is a queue, and the
                                // button says so; a source that can be steered gets the send-now beside it.
                                midTurn = when {
                                    pane.runState != "running" -> null
                                    pane.abilities.canQueue -> MidTurn.Queued
                                    pane.abilities.canUnqueue -> MidTurn.Joined
                                    else -> null
                                },
                                onSendNow = if (pane.runState == "running" && pane.abilities.canSendNow && !io.readOnly) {
                                    { text ->
                                        val reply = pane.files.take(text, pane.mirror)
                                        val id = newSendId()
                                        pane.sends.sent(reply.said, pane.turns, pane.facets.queued, tell(reply.said, id, "now"), clock(), id, text, reply.files)
                                    }
                                } else {
                                    null
                                },
                                mirror = pane.mirror,
                                mirroring = mirroring,
                                onKeys = type,
                                onCaret = { pane.draftCaret = it },
                                edits = pane.files.edits,
                                onEdit = { pane.files.edits.remove(it) },
                                onLabelGone = pane.files::gone,
                                draft = pane.draft,
                                onDraft = { pane.draft = it },
                                onAttach = if (io.readOnly || !filePickAvailable || !pane.abilities.canAttach) {
                                    null
                                } else {
                                    {
                                        scope.launch {
                                            val picked = pickFile() ?: return@launch
                                            attach(pane, io, picked, typing)
                                        }
                                    }
                                },
                                files = pane.files.all,
                                onOpenFile = { file -> openHeld(file, pane.id, held, openPlace) },
                                onRemoveFile = { file -> pane.files.remove(file.id) },
                                desk = pane.desk,
                                // The keystroke is the node's measurement and arrives with the line, so nothing
                                // here decides what empties a box on a machine it has never seen. It goes as
                                // ordinary `input`, which is the path a device that may not type is already
                                // refused on.
                                onTakeOver = { line -> line.clear?.let { io.send(ClientMsg.InputText(pane.id, it)) } },
                                tools = composerTools,
                                onTool = { control ->
                                    sessionFocus = control
                                    sessionOpen = true
                                },
                                onUsage = { usageOpen = true },
                                onStop = stop.takeIf { stoppable },
                                activity = {
                                    if (tall) {
                                        ActivityLine(
                                            pane,
                                            openTask,
                                            open = ACTIVITY_OPEN in expanded,
                                            onFold = { toggle(ACTIVITY_OPEN) },
                                            now = paneClock.now,
                                            maxHeight = activityMax,
                                            worded = wide,
                                        )
                                    }
                                },
                                onTakeBack = { takeBack(pane, io, info?.agent, mirroring, clock()) },
                            )
                        }
                    },
                )

                // The pane's sheets, drawn over it and dismissed by their own header. Both hold only
                // what the source gave: a sheet with nothing to say is not offered, for the reason the
                // pieces above are not drawn.
                if (sessionOpen) {
                    SessionSheet(pane, io, breakpoint, onDismiss = { sessionOpen = false }, now = paneClock.now, focus = sessionFocus, onOpenTask = {
                        sessionOpen = false
                        openTask(it)
                    })
                }
                if (usageOpen) UsageSheet(pane, breakpoint, onDismiss = { usageOpen = false }, now = paneClock.now)
                taskSheet?.let { task ->
                    TaskOutputSheet(pane, task, io, breakpoint, onDismiss = { taskSheet = null }, now = paneClock.now)
                }
            }
        }
    }
}

// The reply box is the one child of this column that must survive a short window.
//
// **A column measures its unweighted children in index order against what the ones before them
// left**, so the reply box — last in reading order — was last in the queue for room that had
// already gone: rotated with the keys up it measured 0 dp tall and there was nothing to type into
// (#319). The bar above it is a search field, and the transcript is scrollable; both
// can lose height and still be themselves, and the reply box cannot.
//
// So the three are measured in priority order — the composer at its natural height, then the bar
// with what is left, then the transcript with the remainder, which may legitimately be nothing —
// and placed afterwards in the order a reader meets them. The previous shape was a plain `Column`
// with the transcript weighted, which is the same thing for every window tall enough to hold all
// three and silently the wrong thing for every window that is not.
@Composable
internal fun ConversationColumn(
    modifier: Modifier,
    bar: @Composable () -> Unit,
    transcript: @Composable () -> Unit,
    composer: @Composable () -> Unit,
) {
    Layout(contents = listOf(composer, bar, transcript), modifier = modifier) { (composerM, barM, transcriptM), constraints ->
        val width = constraints.maxWidth
        val room = constraints.maxHeight
        fun slot(measurables: List<Measurable>, height: Int, exact: Boolean = false) = measurables.map {
            it.measure(
                Constraints(
                    minWidth = width,
                    maxWidth = width,
                    minHeight = if (exact) height else 0,
                    maxHeight = height,
                ),
            )
        }

        val composed = slot(composerM, room)
        val afterComposer = (room - composed.sumOf { it.height }).coerceAtLeast(0)
        val barred = slot(barM, afterComposer)
        val left = (afterComposer - barred.sumOf { it.height }).coerceAtLeast(0)
        val body = slot(transcriptM, left, exact = true)

        layout(width, room) {
            var y = 0
            barred.forEach {
                it.place(0, y)
                y += it.height
            }
            body.forEach {
                it.place(0, y)
                y += it.height
            }
            composed.forEach {
                it.place(0, y)
                y += it.height
            }
        }
    }
}

@Composable
private fun SearchBar(
    query: String,
    hits: Int,
    // Every matching turn on the machine that holds the transcript, where the node answered. It is
    // not `hits`: that is the list, and the list is capped.
    total: Int?,
    focus: Int,
    // Whether there are older turns the node has not handed over yet, because the search is over
    // the turns this client holds and nothing else: a conversation opens on a page of forty and
    // pages backwards only as the reader reaches the top. A count that did not say so is the
    // shape of defect this project has paid the most for — an answer that looks complete and
    // covers half the question — and it is the sibling surface's rule too (`FindSheet` says both
    // what it found and what it is showing of it).
    older: Boolean,
    // Paging backwards to reach a hit this device does not hold. Said in the bar because the aim
    // is not instant and a press that looks like it did nothing is the thing this whole surface
    // was reported for.
    reaching: Boolean,
    listing: Boolean,
    onQuery: (String) -> Unit,
    onClose: () -> Unit,
    onStep: (Int) -> Unit,
    onListing: (Boolean) -> Unit,
) {
    val tokens = Kampr.tokens
    Row(
        Modifier
            .fillMaxWidth()
            .background(tokens.color.bar)
            .edgeBottom()
            .readingOrder(-1f)
            .padding(horizontal = 12.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SearchField(query, onQuery, Modifier.weight(1f))
        // Three numbers and never more than two of them at once: where the reader is, how many
        // there are, and — only when the list is capped — how many the node found in all.
        val capped = total?.takeIf { it > hits }
        val loaded = if (older) " so far" else ""
        val tally = when {
            query.length < 2 -> "type to search"
            hits == 0 -> if (older) "none so far" else "no matches"
            reaching -> "${focus + 1}/$hits…"
            capped != null -> "${focus + 1}/$hits of $capped"
            else -> "${focus + 1}/$hits$loaded"
        }
        KText(
            tally,
            tokens.type.meta,
            if (hits == 0 && query.length >= 2) tokens.color.blocked else tokens.color.mute,
            Modifier.announce(
                when {
                    query.length < 2 -> "Type to search"

                    hits == 0 -> if (older) "No matches in the turns loaded so far" else "No matches"

                    reaching -> "Match ${focus + 1} of $hits, loading the turns it is in"

                    capped != null -> "Match ${focus + 1} of $hits listed, $capped in the transcript"

                    else ->
                        "Match ${focus + 1} of $hits" +
                            if (older) " in the turns loaded so far" else ""
                },
            ),
        )
        // Offered only while there is a list to show, and it is the affordance the stepping
        // arrows cannot be: forty turns of prose between two hits is forty turns of scrolling to
        // compare them.
        if (hits > 0) {
            GlyphTarget(
                if (listing) ConversationIcons.speech else ConversationIcons.file,
                if (listing) "Back to the transcript" else "List the matches",
                if (listing) tokens.color.accent else tokens.color.dim,
                { onListing(!listing) },
                target = LocalTouch.current,
                glyph = 13.dp,
            )
        }
        GlyphTarget(
            ConversationIcons.up,
            "Previous match",
            tokens.color.dim,
            { onStep(-1) },
            target = LocalTouch.current,
            glyph = 13.dp,
        )
        GlyphTarget(
            ConversationIcons.down,
            "Next match",
            tokens.color.dim,
            { onStep(1) },
            target = LocalTouch.current,
            glyph = 13.dp,
        )
        GlyphTarget(
            ConversationIcons.close,
            "Close search",
            tokens.color.mute,
            onClose,
            target = LocalTouch.current,
            glyph = 13.dp,
        )
    }
}

@Composable
private fun SearchField(query: String, onQuery: (String) -> Unit, modifier: Modifier) {
    val tokens = Kampr.tokens
    val field = remember { TextFieldState(query) }
    OnTyped(field) { _, now -> onQuery(now) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val pill = RoundedCornerShape(tokens.radii.sm)
    Box(
        modifier
            .background(tokens.color.surface, pill)
            .edge(tokens.card, pill)
            .padding(horizontal = 10.dp, vertical = 7.dp),
    ) {
        if (field.text.isEmpty()) KText("search the transcript", tokens.type.caption, tokens.color.mute)
        BasicTextField(
            state = field,
            modifier = Modifier.fillMaxWidth().focusRequester(focus).named("Search the transcript"),
            textStyle = tokens.type.caption.copy(color = tokens.color.text),
            cursorBrush = SolidColor(tokens.color.accent),
        )
    }
}

// A harness with no journal adapter has no conversation. That is a fact about the pane, not a
// failure, so it reads as one and hands the reader the view that does work.
@Composable
private fun AbsentConversation(info: PaneInfo, modifier: Modifier, onTerminal: () -> Unit) {
    val tokens = Kampr.tokens
    Box(modifier.fillMaxSize().background(tokens.color.bg), contentAlignment = Alignment.Center) {
        Surface(Modifier.widthIn(max = 380.dp).padding(24.dp), radius = tokens.radii.lg) {
            Column(
                Modifier.padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(11.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                IconGlyph(ConversationIcons.speech, 20.dp, tokens.color.mute)
                KText(
                    if (info.agent == null) "This pane is a shell" else "No transcript for ${info.agent}",
                    tokens.type.cardTitle,
                    tokens.color.text,
                )
                KText(
                    if (info.agent == null) {
                        "Its history is the terminal's own scrollback."
                    } else {
                        "This node has no journal adapter for that harness, so there is nothing to read here."
                    },
                    tokens.type.caption,
                    tokens.color.dim,
                    maxLines = 3,
                )
                Box(Modifier.height(2.dp))
                QuietAction(
                    "Open the terminal view",
                    onTerminal,
                    Modifier.fillMaxWidth(),
                    label = "Open the terminal view of this pane instead",
                )
            }
        }
    }
}
