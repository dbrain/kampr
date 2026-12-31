package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.Action
import dev.kampr.shared.wire.ContextUse
import dev.kampr.shared.wire.Control
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.EditKeys
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.FindMatch
import dev.kampr.shared.wire.Limits
import dev.kampr.shared.wire.LiveTurn
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.SessionFacts
import dev.kampr.shared.wire.Suggestion
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.Trouble
import dev.kampr.shared.wire.Turn

// What the pane's own composer holds, and the keystroke measured to empty it. `clear` is null for
// a harness nobody has measured one for, which is a takeover that is not offered rather than one
// that guesses a key — and the wrong key is worse than none: `ctrl+u` takes a single visual row of
// Claude's wrapped buffer, and `ctrl+c` arms an exit on agy.
//
// `text` is empty for a box that is drawn with nothing in it, which a reply box can still type into
// when `keys` came with it; no line at all is a pane whose box is not taking keys.
data class Landing(val turn: String, val query: String, val line: String, val role: String)

data class DeskLine(val text: String, val clear: String?, val caret: Int? = null, val keys: EditKeys? = null)

// The depth a client keeps, and it is **the node's own** rather than a display cap.
//
// `send_history` re-bases every delta onto this client's end, so a ring the node trimmed is
// invisible from here and `totalRows` was monotonic by construction — past this the client was the
// only copy of rows nothing can re-serve, growing for the life of the watch. There is no
// `scrollback.load` and there cannot be one (#51), so holding what the node holds is the deepest
// honest bound: no pane that has genuinely produced this much loses a row that was ever fetchable.
// Mirrored from `crates/kampr-core/src/scrollback.rs`.
const val SCROLLBACK_MAX_ROWS = 20_000

// How many turns a pane keeps once it has been left. Two `PAGE`s of the node's own, so a reader
// coming back opens on a full screen and the fetch that follows is the one they asked for.
const val CONVO_KEEP = 80
private const val SCROLLBACK_MAX_BYTES = 8 * 1024 * 1024

class ScrollbackStore {
    private val rows = LinkedHashMap<Int, RowDiff>()
    private var bytes = 0

    // **Snapshot state, because the surface is as tall as the ring is deep.** `TerminalView`
    // derives the whole geometry from these in its composition body — `originY`, the travel, both
    // floors, whether the wheel belongs to Kampr or to the program — while the renderer that
    // consumes that geometry indexes rows in a `drawBehind` which `gridRevision` *does* invalidate.
    // Held in plain `var`s the two disagreed by exactly one batch every time output scrolled the
    // grid without moving the caret: nothing told the composition the surface had grown, so the
    // picture was drawn a batch too low and stayed there, and the next batch added to it.
    //
    // `df -h` on a full screen is that pane precisely. The prompt lands on the same row at the
    // same column after every run, so `pane.cursor` — the only snapshot state that body reads
    // about the pane's shape — never changes, and the operator watched the terminal walk back
    // into its own history one command at a time and stop there.
    var fromTop: Int by mutableIntStateOf(0)
        private set
    var totalRows: Int by mutableIntStateOf(0)
        private set
    var complete: Boolean by mutableStateOf(false)
        private set
    var capped: Boolean by mutableStateOf(false)
        private set

    private var highestIndex = -1

    // The era of the rows held, as the node numbers them. See `ServerMsg.Scrollback.era`.
    private var era = 0

    // How many times the ring has been thrown away and started again, which is not the same event
    // as history arriving and must not be read as one. A discard is the node saying it no longer
    // vouches for these rows — a harness taking the alternate screen, or two reads that shared no
    // overlap (ADR 0004) — and what comes back afterwards is the same rows a second time rather
    // than rows the pane produced. Counted rather than flagged so a reader of it can tell "since I
    // last looked" from "right now" without anything having to clear it.
    var restarts: Int by mutableIntStateOf(0)
        private set

    // History arrives as one document then tails; a later message carries only new rows, so it
    // must never shrink what is already held. The node re-bases every delta's from_top onto the
    // client's known end (`send_history`), so an advanced from_top is the ordinary tail, not a
    // discard — only a start outside the held range is a gap it could not stitch. Same predicate
    // as History::absorb in kampr-mesh, which is the other end of this wire.
    fun apply(msg: ServerMsg.Scrollback) {
        // A document holding *nothing* at or past the client's end is the node saying it no longer
        // has history for this pane — not a tail that grew by no rows. A poll with nothing new
        // still reports the ring's whole depth, so `totalRows == 0` is the discriminator.
        //
        // It exists because a harness on the alternate screen takes herdr's ring with it: Claude
        // Code sends `?1049h` and never `3J`, so the shell session that ran before it comes back
        // untouched on exit and not one row of the conversation is ever in the ring. The node
        // stops vouching for that shell era the moment the harness owns the screen, and its base
        // lands exactly on the client's end — which `restart` alone reads as an ordinary tail, so
        // the client went on drawing 363 dead rows under a live conversation.
        //
        // The cost of getting this wrong is not only the wrong rows: `TerminalView` hands the
        // wheel to the pane only while `historyRows == 0`, so a client still holding them scrolls
        // them instead of letting Claude scroll its own transcript.
        val discarded = msg.totalRows == 0 && msg.rows.isEmpty() && msg.fromTop >= fromTop + totalRows
        // **The era is the only thing that can say it, and the indices actively lie.** A ring the
        // node discarded advances past everything it dropped, so its refill lands exactly on this
        // client's end — the shape of an ordinary tail, and the shape of a harness giving the
        // alternate screen back with the same shell era in it a second time (probe #498). Read as
        // growth, every row of it moved a parked reader up the pane: the operator quit Claude on a
        // phone and the surface jumped back into a `top` they had run before it.
        val reborn = msg.era != era
        era = msg.era
        val restart = reborn || discarded || msg.fromTop < fromTop || msg.fromTop > fromTop + totalRows
        if (restart) {
            restarts++
            fromTop = msg.fromTop
            rows.clear()
            bytes = 0
            highestIndex = -1
            totalRows = 0
        }
        complete = msg.complete
        capped = msg.capped || capped
        for (row in msg.rows) {
            rows.put(row.row, row)?.let { bytes -= it.weight() }
            bytes += row.weight()
            if (row.row > highestIndex) highestIndex = row.row
        }
        val held = if (highestIndex >= fromTop) highestIndex - fromTop + 1 else 0
        totalRows = maxOf(msg.totalRows, held)
        trim()
    }

    // From the top, which is the same end and the same two bounds the node's own ring trims on.
    private fun trim() {
        while (totalRows > SCROLLBACK_MAX_ROWS || (bytes > SCROLLBACK_MAX_BYTES && totalRows > 1)) {
            rows.remove(fromTop)?.let { bytes -= it.weight() }
            fromTop++
            totalRows--
            capped = true
        }
    }

    // Absolute ring indices run [fromTop, fromTop + totalRows); from_top advances when the
    // node discards rows across a gap, so totalRows is the depth, not the highest index.
    val historyRows: Int get() = totalRows

    fun row(index: Int): RowDiff? = rows[index]

    fun clear() {
        rows.clear()
        bytes = 0
        fromTop = 0
        totalRows = 0
        highestIndex = -1
        complete = false
        capped = false
        era = 0
        restarts++
    }
}

private fun RowDiff.weight(): Int = runs.sumOf { it.x.length }

// Counted in herd sweeps rather than in seconds, because the sweep is what produces the evidence
// and a wall-clock threshold would only be that number in disguise. The sweep runs every 3s for as
// long as any pane is being streamed, so three separate sweeps each reporting this pane moving is
// at least six seconds of the node watching it work while handing this client not one frame —
// against a measured change-to-client latency of ~190ms, which is thirty round trips of slack.
//
// The number that matters is the floor, not the ceiling. One sweep is a race: a herd patch can
// legitimately overtake the grid frame for the same change by a sweep's width. Two is a race that
// happened twice. Three is not a race, and it still costs an idle pane nothing at all, because an
// idle pane never moves either reading this counts.
private const val QUIET_AFTER_MOVES = 3

// What the node's socket plane says happened to this pane, read off the herd it is already
// sending. Both readings are output-correlated and neither can be produced by a pane sitting
// idle: rows only enter the scrollback ring when the pane writes lines that scroll off it, and an
// agent's status only moves when the harness does something.
//
// Both, and not either alone, because the pane this was written for had neither on its own. A
// full-screen agent on the alt screen keeps no scrollback at all (its ring is flat at zero), and a
// plain shell has no agent status to move — so a detector built on one of them is blind to exactly
// half the panes in the product, and the half it was blind to was `codex`.
fun paneMoved(before: PaneInfo, after: PaneInfo): Boolean = after.scrollbackRows > before.scrollbackRows || after.agentStatus != before.agentStatus

// One conversation a pane's agent launched. A page of one is always `fresh` — it has nothing in
// common with the pane's transcript to merge into — but a page of it can still be asked for with a
// `before`, so the turns merge among themselves by the rule the pane's own turns use.
private val SUB_REFUSALS = setOf("not_found", "unsupported", "session_unavailable")

private val LiveTurn.withdrawn: Boolean get() = text.isEmpty() && tools.isEmpty() && thinking == null

@Stable
class SubConversation(val handle: String) {
    val turns = mutableStateListOf<Turn>()

    var cursor by mutableStateOf<String?>(null)
        private set
    var more by mutableStateOf(false)
        private set

    // True from the moment a page has landed, which is what tells an empty conversation apart
    // from one that has not answered yet.
    var loaded by mutableStateOf(false)
        private set

    // The row the reader left it on, and how far into it. Null is the end, which is where one opens.
    var place: Pair<String, Int>? = null

    // The node's no, in its own words. A refused ask is answered by an `error` naming the pane and
    // nothing else, so without this the panel waits for ever on a page that is never coming.
    var refused by mutableStateOf<String?>(null)
        private set

    internal var awaiting = false
        private set

    val sends = PendingSends()
    var draft = ""

    var live by mutableStateOf<LiveTurn?>(null)
        private set
    val thoughts = Thoughts()
    val wholes = Wholes(turns)

    internal fun apply(live: LiveTurn) {
        this.live = live.takeUnless { it.withdrawn }
        if (live.thinking == null) thoughts.thoughtEnded()
    }

    internal fun dropped() {
        sends.dropped()
        live = null
        thoughts.clear()
        wholes.clear()
    }

    internal fun released(): Boolean {
        live = null
        thoughts.clear()
        wholes.clear()
        turns.clear()
        cursor = null
        more = false
        loaded = false
        place = null
        refused = null
        awaiting = false
        return draft.isEmpty() && sends.all.isEmpty()
    }

    internal fun asked() {
        awaiting = true
        refused = null
    }

    internal fun refuse(why: String) {
        awaiting = false
        refused = why
    }

    fun apply(msg: ServerMsg.Convo) {
        mergeTurns(turns, msg.turns)
        if (msg.fresh) {
            thoughts.reopened()
            wholes.reopened()
        }
        cursor = msg.cursor
        more = msg.more
        loaded = true
        awaiting = false
        refused = null
        sends.read(turns)
    }

    // What the conversation has grown by since it was opened, anchored against what is drawn and
    // otherwise filed **below** it.
    //
    // Not the page's fallback. A page runs *backwards* and files an unplaceable turn above what
    // the reader holds; a transcript that is still being written runs forwards, and the same
    // fallback put the newest step at the top, above turns the agent took before it. That is the
    // pane's own `convo` / `convo.turn` distinction, and a launched conversation has both halves
    // for the same reason — including the half that reaches back past the window the reader was
    // given, which is what filed old turns under new ones (#411).
    fun apply(turns: List<Turn>) {
        mergeTurns(this.turns, turns, Unanchored.Below)
        loaded = true
        sends.read(this.turns)
    }
}

// A page merges by id, and an id the client does not hold goes where the page puts it — after the
// last turn the two have in common, before the next one. Transcript order is the node's, not the
// client's: a resumed session stamps later records with earlier times, and sorting on `at` would
// shuffle a real conversation.
//
// Unconditional prepending was the rule, written for `convo.load`, which pages *backwards*. A
// journal that is closed and re-opened on the same transcript pages *forwards*: the turns the
// client is missing are the ones written while the pump was down, and every one of them landed at
// index 0 — the newest turn in the conversation, above turns from hours earlier, on a view pinned
// to the bottom. That is a message that was never dropped and never seen, and never revisited
// either, because the node had recorded it as delivered.
//
// Prepending is still what happens when the page and the conversation share nothing, which is the
// older-page case the rule was written for and the only case where position is a guess.
// Where turns the message carries and the client has never seen go when there is nothing in it to
// anchor them against.
//
// Anchoring is the ordinary case and it is the same on both routes: an unrecognised turn belongs
// immediately before the next turn the message names that *is* recognised, because a message lists
// its turns in the transcript's own order. Only a message with no landmark in it at all has to be
// placed as a whole, and the two routes want opposite ends — `convo.load` reaches backwards for
// older turns, and the tail of a watched pane is newer.
enum class Unanchored { Above, Below }

// The node's reserved id for the message a harness is still painting: revised under this id as the
// text grows, and withdrawn under it — same id, no blocks — when the record lands.
const val LIVE_TURN_ID = "live"

fun mergeTurns(into: MutableList<Turn>, page: List<Turn>, unanchored: Unanchored = Unanchored.Above) {
    var after = -1
    val waiting = mutableListOf<Turn>()
    for (turn in page) {
        val at = into.indexOfFirst { it.id == turn.id }
        if (at < 0) {
            waiting += turn
            continue
        }
        into[at] = turn.keeping(into[at])
        after = at
        if (waiting.isNotEmpty()) {
            into.addAll(at, waiting)
            after = at + waiting.size
            waiting.clear()
        }
    }
    if (waiting.isEmpty()) return
    val at = when {
        after >= 0 -> after + 1
        unanchored == Unanchored.Above -> 0
        else -> into.size
    }
    into.addAll(at, waiting)
}

@Stable
class PaneState(val id: String, val styles: StyleTable) {
    val cells = CellBuffer(80, 24)
    val links = mutableListOf<String>()
    val scrollback = ScrollbackStore()
    val turns = mutableStateListOf<Turn>()
    private val subs = mutableStateMapOf<String, SubConversation>()

    var cursor by mutableStateOf(Cursor())
        private set
    var stale by mutableStateOf(false)

    // What the node said the last grid is, on a watch that asked for a reflowed one.
    var reflow by mutableStateOf<String?>(null)
        private set

    // **Whether the transcript on screen has been confirmed against the node on this connection.**
    // The grid and the conversation are served by different machinery and only one of them is
    // warm: a pane's stream is held across a re-watch by the registry (#252), so the terminal
    // reattaches to a live emulator, while the conversation is opened inside the pump that the
    // watch created and is cold every time — resolve, fold, page. Nothing pruned the turns already
    // drawn in that gap, and `stale` could not cover it because `stale` is the grid's reading:
    // gated on `painted` and cleared by the next frame, which arrives long before the page does.
    // So a conversation from a session that had been `/clear`ed sat there looking live (#393).
    var convoConfirmed by mutableStateOf(false)
        internal set
    var painted by mutableStateOf(false)
        private set
    var pending by mutableStateOf<ServerMsg.Pending?>(null)
        internal set

    // A reply half written and not yet sent. It belongs to the pane rather than to the composer,
    // which leaves the composition every time the operator looks at the terminal.
    //
    // **Kept across a dropped socket, unlike `pending`.** A question is dropped because answering
    // a stale one puts a key into a pane with nothing matching to take it; a draft is the
    // operator's own sentence, and losing it to a blink of the network is the complaint this
    // exists to answer.
    var draft by mutableStateOf("")

    var recalledAt = 0.0

    // Where the reply box's caret is in the draft, which is where a picture goes.
    var draftCaret = 0

    // What the draft has typed into the pane's own box, held beside it for the same reason: a
    // composer that came back without it took a line already in the pane for one still to be
    // typed, and sent it again on top of itself.
    val mirror = ComposerMirror()

    val files = PendingFiles()

    val sends = PendingSends()

    val hooks = ClaudeHooksOffer()

    val pictures = PanePictures()

    // The node's answer to the last transcript search on this pane. On the pane rather than on the
    // store, because it is read where the transcript is: a result set naming turn ids belongs to
    // one transcript, and handing it to another pane's view would aim at turns it has never heard
    // of. Dropped when the transcript is replaced, for exactly that reason.
    var convoFound by mutableStateOf<ServerMsg.ConvoFound?>(null)
        internal set

    // The turn this conversation was opened on from outside it, until its view has gone there.
    var landing by mutableStateOf<Landing?>(null)

    // The scrollback match the grid was asked to show, until it has.
    var findAt by mutableStateOf<FindMatch?>(null)

    var convoCursor by mutableStateOf<String?>(null)
        private set
    var convoMore by mutableStateOf(false)
        private set

    // Two, because the grid and the conversation are drawn by different surfaces off different
    // streams: one count made every conversation frame repaint the grid beside it, and every grid
    // patch recompose the transcript.
    var gridRevision by mutableIntStateOf(0)
        private set
    var convoRevision by mutableIntStateOf(0)
        private set

    // How many times the node's *other* half has reported this pane moving with no frame arriving
    // in between. See [`paneMoved`] for what counts as moving and why an idle pane cannot.
    var unshownMoves by mutableIntStateOf(0)
        private set

    // **A pane whose frames have stopped while its connection is healthy.** This is the state the
    // browser report was made of and the one nothing in the client could see: the socket was up,
    // the herd list was fresh, this pane's own conversation was answering on that same socket, and
    // its grid sat on a screen minutes old. Every existing signal is downstream of the socket
    // dying — `stale` means "the socket went away since we last painted" — so all of them said the
    // pane was fine.
    //
    // It is not a timeout, and that is the whole of why it is safe. A pane nobody is typing in is
    // legitimately silent for hours, so elapsed silence is not evidence of anything. What this
    // counts is a *contradiction*: the node's socket plane keeps saying this pane is doing things
    // while the node's stream plane delivers nothing, and the two planes fail independently
    // (#233). An idle pane contributes nothing to either side of it.
    val quiet: Boolean
        get() = painted && !stale && unshownMoves >= QUIET_AFTER_MOVES

    fun noteMoved() {
        if (painted) unshownMoves++
    }

    // The node saying outright what the count above can only infer: this pane's frames have
    // stopped. It is latched into the same state rather than shown as its own notice because the
    // notice does not survive — `dropRepairedFault` clears a `stream_unavailable` as soon as the
    // pane's herd entry carries no `detail`, which a per-pane stream death never sets, so the
    // banner would be taken down by the next sweep three seconds later. One vocabulary, and it
    // clears the way everything else here does: when a frame arrives.
    fun noteStreamStopped() {
        if (painted) unshownMoves = QUIET_AFTER_MOVES
    }

    // Keystrokes that never left the device. Counted rather than flagged, because "nothing you
    // typed for the last thirty seconds arrived" is a different fact from "one key was lost".
    var undelivered by mutableIntStateOf(0)
        private set

    fun noteUndelivered() {
        undelivered++
    }

    fun noteDelivered() {
        if (undelivered != 0) undelivered = 0
    }

    fun applyReset(msg: ServerMsg.GridReset) {
        cells.resize(msg.cols, msg.rows)
        cells.clear()
        for (row in msg.rowsData) cells.apply(row)
        cursor = msg.cursor
        reflow = msg.reflow
        // A reset carries the pane's whole link table from index 0, because a full repaint clears
        // herdr's; only a patch carries the suffix.
        links.clear()
        links += msg.links
        pictures.forgetMissing()
        painted = true
        stale = false
        unshownMoves = 0
        gridRevision++
    }

    fun applyPatch(msg: ServerMsg.GridPatch) {
        for (row in msg.rows) cells.apply(row)
        msg.cursor?.let { cursor = it }
        links += msg.links
        stale = false
        unshownMoves = 0
        gridRevision++
    }

    fun applyScrollback(msg: ServerMsg.Scrollback) {
        scrollback.apply(msg)
        gridRevision++
    }

    fun applyConvo(msg: ServerMsg.Convo) {
        convoConfirmed = true
        mergeTurns(turns, msg.turns)
        convoCursor = msg.cursor
        convoMore = msg.more
        sends.heard(turns, facets.queued)
        convoRevision++
    }

    // A conversation the pane's agent launched, held apart from the pane's own turns and keyed by
    // the opaque handle the `sub` block carried. Apart is the whole of it: a launched conversation
    // shares no turn id with the pane's, so merging one in would put a subagent's words in the
    // transcript as the pane's own reply — the one thing the wire went out of its way to prevent
    // by refusing to inline them.
    fun applySubConvo(msg: ServerMsg.Convo) {
        val handle = msg.sub ?: return
        sub(handle).apply(msg)
        convoRevision++
    }

    // What a pane keeps once nobody is looking at it.
    //
    // Enough to open on without a fetch, and the newest turns rather than the oldest. Dropping the
    // rest costs one round trip and no wire change: `convo.load`'s `before` is resolved against the
    // node's whole folded transcript by turn id, so the oldest turn still held is itself a valid
    // cursor — and the whole 1053-turn walk of the operator's own transcript took 15.4 ms.
    //
    // Only ever on a pane that has been left. Pruning one on screen would race the conversation's
    // own "load earlier", which re-asks whenever the cursor moves and the reader is near the top.
    fun pruneConversation(keep: Int = CONVO_KEEP) {
        subs.entries.filter { it.value.released() }.map { it.key }.forEach(subs::remove)
        val over = turns.size - keep
        if (over > 0) {
            turns.subList(0, over).clear()
            convoMore = true
        }
        convoCursor = turns.firstOrNull()?.id ?: convoCursor
        convoRevision++
    }

    fun sub(handle: String): SubConversation = subs.getOrPut(handle) { SubConversation(handle) }

    fun subOrNull(handle: String): SubConversation? = subs[handle]

    private var askedSub: String? = null

    fun askSub(handle: String) {
        sub(handle).asked()
        askedSub = handle
    }

    // The same attribution `refuseFollow` makes: the node answers a `convo.sub` it cannot serve
    // with a pane-wide `error`, and the one ask still waiting is what it is about.
    internal fun refuseSub(code: String, why: String): Boolean {
        val sub = askedSub?.takeIf { code in SUB_REFUSALS }?.let(subs::get)?.takeIf { it.awaiting } ?: return false
        sub.refuse(why)
        askedSub = null
        return true
    }

    internal fun refuseSaying(why: String) = subs.values.forEach { it.sends.refused(why) }

    // What the harness has recorded about the session, replaced wholesale by every frame that
    // carries it. See [`ServerMsg.ConvoFacets`]: the node republishes when the queue moves, so the
    // newest frame *is* the queue and merging one in would leave a delivered prompt standing.
    //
    // Kept across a dropped socket, unlike `pending`. The queue is a description of the pane and
    // not a question waiting on this client's answer, so a stale one is dated rather than wrong —
    // the same rule the turns are held under — and re-opening the conversation republishes it.
    var facets by mutableStateOf(Facets())
        private set

    fun applyFacets(msg: ServerMsg.ConvoFacets) {
        facets = msg.facets
        sends.heard(turns, facets.queued)
        convoRevision++
    }

    // What is sitting in the pane's own composer, and the key measured to take it out. Null is a
    // box with nothing to show and nothing to type into: the node publishes `text: null` when the
    // desk empties it, and holding the last line instead would leave the strip claiming a sentence
    // that is no longer there.
    //
    // Kept across a dropped socket for the same reason `facets` is — it describes the pane rather
    // than asking this client anything, so a stale one is dated and not wrong.
    var desk by mutableStateOf<DeskLine?>(null)
        private set

    fun applyComposer(msg: ServerMsg.ConvoComposer) {
        desk = if (msg.text == null && msg.keys == null) null else DeskLine(msg.text.orEmpty(), msg.clear, msg.caret, msg.keys)
        convoRevision++
    }

    fun applyConvoTurn(msg: ServerMsg.ConvoTurn) {
        // **A launched conversation's turns are never the pane's own.** Appending them here would
        // put a subagent's words in the parent's voice, which is the one thing the whole `sub`
        // shape exists to prevent — and it is the shape a growing transcript arrives in, so this
        // is the path it would happen on.
        msg.sub?.let { handle ->
            sub(handle).apply(msg.turns)
            convoRevision++
            return
        }
        // **Not an append.** A revision is what a re-watch is served, and the node's page runs
        // back past its own bound to the question that opens the reply it landed in — so a
        // revision routinely names turns older than the window this client is holding. Filed at
        // the end, those became the newest thing on a view that pins to its own end, and the
        // reader was left looking at a message from an hour before (#411).
        // **The preview is always the newest thing this pane has to say**, and it is the one turn
        // whose id outlives what it was carrying: the harness's message is revised under it as the
        // text grows and withdrawn under it when the record lands. Merged by id like any other
        // turn, that withdrawal *replaces* the preview where it stands rather than taking it out,
        // so every turn filed afterwards goes below it — and the next message's preview reappears
        // in the slot the last one left, in the middle of the conversation, growing above messages
        // older than it. Taken out and appended, it is where the reader is already looking.
        val (live, recorded) = msg.turns.partition { it.id == LIVE_TURN_ID }
        if (live.isNotEmpty()) turns.removeAll { it.id == LIVE_TURN_ID }
        mergeTurns(turns, recorded, Unanchored.Below)
        turns += live.filter { it.blocks.isNotEmpty() }
        // A pane that has moved to a session which has written nothing is withdrawn turn by turn,
        // and what that leaves is a transcript with nothing drawable in it — but the cursor and
        // the `more` flag it was paged under outlive the turns, and they name a transcript this
        // pane is no longer on. The view then opens at the top of an empty list, offers "loading
        // earlier turns" against them, and its `convo.load` is answered `not_found` by a node with
        // no journal to page: the refusal an operator sees on the pane where they quit an agent
        // and ran it again. A conversation with nothing left in it has no older half either.
        if (turns.none { it.blocks.isNotEmpty() }) {
            convoMore = false
            convoCursor = null
        }
        sends.heard(turns, facets.queued)
        convoRevision++
    }

    // The last thing the node refused about this pane, in its own words. Held here so it can be
    // said on the pane it is about rather than only over whatever screen happened to be open — a
    // refusal about a pane the operator is not looking at is news for when they arrive at it.
    var refusal: String? by mutableStateOf(null)
        internal set

    fun clearRefusal() {
        refusal = null
    }

    // --- The conversation seam's own state (docs/21 Phase 2a).
    //
    // Every one of these is drawn only where `abilities` and a frame say there is something to
    // draw: a source that declares nothing leaves every one of them empty, and an empty one takes
    // no room. That is the rule the pane is judged on.

    // What the source can do, as it said it. Kept across a dropped socket for the reason
    // `facets` is: it describes the source, and a reconnect republishes it.
    var abilities by mutableStateOf(Abilities())
        internal set

    // The message being written, as the source streams it. **Not** a turn in `turns`: it is
    // withdrawn and re-sent with every revision, and the recorded turn that replaces it arrives
    // through `convo.turn`. Cleared on a dropped socket, where the turn it was previewing may
    // have finished.
    var live by mutableStateOf<LiveTurn?>(null)
        internal set

    // The tasks the source is running, newest frame is the whole of it: the node republishes the
    // list, so a frame replaces rather than merges, for the reason `facets` replaces. Dropped with
    // the socket: an older node never says that a list it did not see change is empty.
    val tasks = mutableStateListOf<Task>()

    // A watched task's output, keyed by task id and held until the socket goes: the follow is
    // per-socket, and the output is what a reader opened it to read.
    val taskOutput = mutableStateMapOf<String, TaskOutput>()

    // How often the node has opened this conversation. A follow lives as long as one opening.
    var openings by mutableIntStateOf(0)
        private set
    private var following: String? = null

    fun follow(task: String) {
        following = task
        taskOutput[task]?.refused = false
    }

    fun unfollow(task: String) {
        if (following == task) following = null
    }

    // An error names the pane and not the verb, so it is the follow's while one waits on a first
    // answer.
    internal fun refuseFollow(code: String): Boolean {
        val task = following?.takeIf { code == "not_found" || code == "unsupported" || code == "session_unavailable" } ?: return false
        val out = taskOutput.getOrPut(task) { TaskOutput(task) }
        if (out.lines.isNotEmpty() || out.ended != null) return false
        out.refused = true
        return true
    }

    // The seam's word for what the pane is doing: `idle`, `running`, `waiting`, `paused`,
    // `ended`. A running turn may have finished while the socket was down, so this is cleared on
    // a drop and re-said by the node's next `convo.state`.
    var runState by mutableStateOf<String?>(null)
        internal set

    // What is wrong with the pane right now, in the source's words. Cleared on a drop for the
    // reason `pending` is: a trouble that retried itself to death while the socket was down would
    // stand on screen saying it was still retrying.
    var trouble by mutableStateOf<Trouble?>(null)
        internal set

    // What the harness wrote down about the session: who pays, which model, which mode. Kept
    // across a dropped socket for the reason `facets` is.
    var session by mutableStateOf<SessionFacts?>(null)
        internal set

    // The settings and verbs the source listed, and the plan's usage. Kept across a dropped
    // socket for the reason `facets` is: they describe the pane and a reconnect republishes them.
    var controls by mutableStateOf<List<Control>>(emptyList())
        internal set
    var actions by mutableStateOf<List<Action>>(emptyList())
        internal set
    var limits by mutableStateOf<Limits?>(null)
        internal set
    var context by mutableStateOf<ContextUse?>(null)
        internal set

    // What the source suggested for the prefix the operator is typing. Transient: it is an answer
    // to a line that is about to change, and a suggestion list for a word nobody is typing any
    // more is chrome with nothing to point at.
    var suggested by mutableStateOf<List<Suggestion>>(emptyList())
        internal set
    var suggestedKind by mutableStateOf("")
        internal set
    var suggestedQuery by mutableStateOf("")
        internal set

    // What an action the client sent did, and what it said back. Transient for the same reason.
    var acted by mutableStateOf<ServerMsg.ConvoActed?>(null)
        internal set

    fun applyAbilities(msg: ServerMsg.ConvoAbilities) {
        abilities = msg.abilities
        openings++
        thoughts.reopened()
        wholes.reopened()
        convoRevision++
    }

    fun applyLive(msg: ServerMsg.ConvoLive) {
        // An empty live is the turn being withdrawn, the same shape `ConvoComposer` uses for an
        // emptied box.
        live = msg.live.takeUnless { it.withdrawn }
        if (msg.live.thinking == null) thoughts.thoughtEnded()
        convoRevision++
    }

    // A launched conversation nobody opened here was opened by somebody else on the same watch.
    fun applySubLive(msg: ServerMsg.ConvoSubLive) {
        subs[msg.sub]?.apply(msg.live)
    }

    val thoughts = Thoughts()
    val wholes = Wholes(turns)

    fun applyPiece(msg: ServerMsg.ConvoPiece) {
        (if (msg.sub == null) wholes else subs[msg.sub]?.wholes)?.apply(msg)
        convoRevision++
    }

    fun applyThought(msg: ServerMsg.ConvoThought) {
        (if (msg.sub == null) thoughts else subs[msg.sub]?.thoughts)?.apply(msg)
    }

    fun applyTasks(msg: ServerMsg.ConvoTasks) {
        tasks.clear()
        tasks += msg.tasks
        convoRevision++
    }

    fun applyTaskOutput(msg: ServerMsg.ConvoTask) {
        taskOutput.getOrPut(msg.id) { TaskOutput(msg.id) }.apply(msg)
        convoRevision++
    }

    fun applyState(msg: ServerMsg.ConvoState) {
        runState = msg.state
        convoRevision++
    }

    fun applyTrouble(msg: ServerMsg.ConvoTrouble) {
        trouble = msg.trouble
        convoRevision++
    }

    fun applySession(msg: ServerMsg.ConvoSession) {
        session = msg.facts
        convoRevision++
    }

    fun applyControls(msg: ServerMsg.ConvoControls) {
        controls = msg.controls
        convoRevision++
    }

    fun applyActions(msg: ServerMsg.ConvoActions) {
        actions = msg.actions
        convoRevision++
    }

    fun applyLimits(msg: ServerMsg.ConvoLimits) {
        limits = msg.limits
        convoRevision++
    }

    fun applyContext(msg: ServerMsg.ConvoContext) {
        context = msg.context
        convoRevision++
    }

    fun applySuggested(msg: ServerMsg.ConvoSuggested) {
        suggested = msg.items
        suggestedKind = msg.kind
        suggestedQuery = msg.query
        convoRevision++
    }

    fun applyActed(msg: ServerMsg.ConvoActed) {
        acted = msg
        convoRevision++
    }

    // Words taken back go in front of whatever has been typed since, never over it.
    internal fun inputStands(msg: ServerMsg.ConvoInput) {
        sends.stands(msg.id, msg.state, msg.text, turns)?.let(::putBack)
    }

    fun putBack(send: PendingSend) {
        files.putBack(send.files)
        write(if (draft.isBlank()) send.words else "${send.words}\n\n$draft")
    }

    // The box holds its own text once it is composed, so a draft written from outside it has to be
    // handed to it as well.
    fun write(text: String) {
        draft = text
        files.edits += BoxEdit.Whole(text)
    }

    fun markStale() {
        refusal = null
        if (painted) stale = true
        convoConfirmed = false
        // Nothing carried across a dropped socket is trustworthy, and a question least of all: the
        // node publishes `pending` on a blocked-state edge and its first attempt at a newly blocked
        // pane carries nothing, so a reconnect would triage the previous connection's question and
        // answer it into a pane with nothing matching to answer.
        pending = null
        hooks.dropped()
        subs.values.forEach { it.dropped() }
        // The seam's live edges go with the socket: a turn may have finished, a trouble may have
        // cleared, and a suggestion list is an answer to a line that is about to change. The
        // pane's descriptions (abilities, session, controls, actions, limits, context) are kept
        // for the reason `facets` is, and a reconnect republishes them.
        live = null
        thoughts.clear()
        wholes.clear()
        // A worker is kept: its reply box stands on it, half typed, and muffit always says its list.
        tasks.removeAll { it.kind != "worker" }
        runState = null
        trouble = null
        taskOutput.clear()
        suggested = emptyList()
        suggestedKind = ""
        suggestedQuery = ""
        acted = null
    }
}
