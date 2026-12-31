package dev.kampr.shared.model

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import dev.kampr.shared.push.Notice
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.Pulls
import dev.kampr.shared.wire.Security
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

sealed interface ConnectionStatus {
    data object Idle : ConnectionStatus
    data object Connecting : ConnectionStatus
    data class Live(val role: String) : ConnectionStatus
    data class Offline(val reason: String, val retryInMs: Long) : ConnectionStatus

    // The node is up and will not have this device. Separate from `Offline` because they are not
    // the same news: one comes back on its own and one never will until somebody pairs again.
    data class Refused(val reason: String) : ConnectionStatus
}

// Enough that a burst of acks — a pane switch is a release and a claim, and a herd of panes can
// answer at once — reaches a collector that is a frame behind rather than being dropped.
private const val ACK_BACKLOG = 32

private const val KEYSTROKE_WINDOW = 21

class KamprStore {
    private val _status = MutableStateFlow<ConnectionStatus>(ConnectionStatus.Idle)
    val status: StateFlow<ConnectionStatus> = _status.asStateFlow()

    private val _hello = MutableStateFlow<ServerMsg.Hello?>(null)
    val hello: StateFlow<ServerMsg.Hello?> = _hello.asStateFlow()

    private val _herd = MutableStateFlow(Herd())
    val herd: StateFlow<Herd> = _herd.asStateFlow()

    // The same herd as snapshot state, because [paneInfo] is read during composition and a
    // `StateFlow.value` read there subscribes to nothing. A patch that only names a pane's agent
    // moves nothing on screen, so a surface that read the flow kept whatever it had decided before
    // the harness was known: Claude, opened before herdr labelled it, was scrolled with cursor
    // keys that walk its prompt history (#613).
    private var herdNow by mutableStateOf(Herd())

    // Snapshot first: a collector of `herd` may run inside the flow's write and read [paneInfo].
    private fun publish(next: Herd) {
        herdNow = next
        _herd.value = next
    }

    private val _failure = MutableStateFlow<ServerMsg.Failure?>(null)
    val failure: StateFlow<ServerMsg.Failure?> = _failure.asStateFlow()

    // The last search and what it matched, for the pane it was about. A result set belongs to one
    // pane: stepping it after switching would scroll a pane to a row out of somebody else's
    // history.
    private val _found = MutableStateFlow<ServerMsg.Found?>(null)
    val found: StateFlow<ServerMsg.Found?> = _found.asStateFlow()

    fun clearFound() {
        _found.value = null
    }

    private val _localRttMs = MutableStateFlow<Double?>(null)
    val localRttMs: StateFlow<Double?> = _localRttMs.asStateFlow()

    private val _prefs = MutableStateFlow<Map<String, PanePrefs>>(emptyMap())
    val prefs: StateFlow<Map<String, PanePrefs>> = _prefs.asStateFlow()

    // The node's fleet book, replaced whole on every frame. Not merged like `prefs`: a delete is
    // an absence, and a merge cannot express one.
    private val _book = MutableStateFlow(ServerMsg.FleetBook())
    val book: StateFlow<ServerMsg.FleetBook> = _book.asStateFlow()

    private val _approvals = MutableStateFlow<List<Approval>>(emptyList())
    val approvals: StateFlow<List<Approval>> = _approvals.asStateFlow()

    private val _nodeCaps = MutableStateFlow<Map<String, ServerMsg.NodeCaps>>(emptyMap())
    val nodeCaps: StateFlow<Map<String, ServerMsg.NodeCaps>> = _nodeCaps.asStateFlow()

    private val _managed = MutableStateFlow<ServerMsg.Managed?>(null)
    val managed: StateFlow<ServerMsg.Managed?> = _managed.asStateFlow()

    // The same acks, in order and without conflation. A state slot answers "what is the sheet in
    // front of the operator waiting for"; a claim that has to know whether the node took its pane
    // needs every answer, and two acks landing in one frame — a release and the claim behind it —
    // leave a slot holding only the second.
    private val _acks = MutableSharedFlow<ServerMsg.Managed>(extraBufferCapacity = ACK_BACKLOG)
    val acks: SharedFlow<ServerMsg.Managed> = _acks.asSharedFlow()

    // Every frame, in order: a delta lost to conflation is a sheet that watches again from scratch.
    private val _docker = MutableSharedFlow<ServerMsg>(extraBufferCapacity = ACK_BACKLOG)
    val docker: SharedFlow<ServerMsg> = _docker.asSharedFlow()

    private val _notices = MutableSharedFlow<Notice>(extraBufferCapacity = ACK_BACKLOG)
    val notices: SharedFlow<Notice> = _notices.asSharedFlow()

    private val _pulls = MutableSharedFlow<Pulls>(extraBufferCapacity = ACK_BACKLOG)
    val pulls: SharedFlow<Pulls> = _pulls.asSharedFlow()

    private val _holdsLost = MutableSharedFlow<String>(extraBufferCapacity = ACK_BACKLOG)
    val holdsLost: SharedFlow<String> = _holdsLost.asSharedFlow()

    private val _copied = MutableSharedFlow<ServerMsg.Copied>(extraBufferCapacity = ACK_BACKLOG)
    val copied: SharedFlow<ServerMsg.Copied> = _copied.asSharedFlow()

    private val _visits = MutableSharedFlow<ServerMsg.Visits>(extraBufferCapacity = ACK_BACKLOG)
    val visits: SharedFlow<ServerMsg.Visits> = _visits.asSharedFlow()

    private val _looking = MutableStateFlow(Looking())
    val looking: StateFlow<Looking> = _looking.asStateFlow()

    fun looked(shown: Boolean) = _looking.update { it.turned(shown) }

    private val paneStates = mutableStateMapOf<String, PaneState>()
    val styles = StyleTable()

    // The role moves under a live socket — the node sends `role` on any mid-session demotion or
    // promotion — so this is snapshot state rather than a field of `hello` read once at connect.
    // Every affordance that gates on it recomposes when it moves; a StateFlow read would not.
    // `hello` itself stays the greeting this connection was given.
    var role: String by mutableStateOf("full")
        private set

    // What the operator is told. A device that silently loses its buttons is nearly as bad as one
    // that keeps buttons which no longer work.
    var roleNote: String? by mutableStateOf(null)
        private set

    val readOnly: Boolean get() = role == "readonly"

    // Only a full device may answer an agent's ask; the node refuses `approve` from any other.
    val decides: Boolean get() = role == "full"

    // A node that does not implement the ops says so, and a read-only device is refused every one
    // of them with not_writer — either way the affordances must be absent, not present-and-failing.
    val canManage: Boolean get() = _hello.value?.caps?.manage == true && !readOnly

    val security: Security get() = _hello.value?.security ?: Security()

    fun capsFor(nodeId: String?): ServerMsg.NodeCaps? = capsFor(nodeId, _nodeCaps.value, _herd.value)

    fun clearManaged() {
        _managed.value = null
    }

    fun prefsFor(paneId: String): PanePrefs = _prefs.value[paneId] ?: PanePrefs()

    // A manage op refused with nothing in front of it to catch the answer. The sheet reads its own
    // ack and shows the reason in place; the + beside a machine opens nothing and closes nothing,
    // so its refusal has nowhere else to land. Subjectless on purpose — it is about neither a pane
    // nor a node the operator is looking at, and `saidOutLoud` speaks those out loud.
    fun noteRefusal(ack: ServerMsg.Managed) {
        if (ack.ok) return
        _failure.value = ServerMsg.Failure(
            code = ack.code ?: ack.op,
            message = ack.message ?: "${ack.op} was refused.",
            pane = null,
        )
    }

    fun dismissFailure() {
        _failure.value?.pane?.let { paneStates[it]?.clearRefusal() }
        _failure.value = null
    }

    fun dismissRoleNote() {
        roleNote = null
    }

    fun pane(id: String): PaneState = paneStates.getOrPut(id) { PaneState(id, styles) }

    fun paneInfo(id: String): PaneInfo? = herdNow.panes.firstOrNull { it.id == id } ?: archived[id]

    // Sessions the archive answered for (docs/30): out of the herd, still opened by their id.
    private var archived by mutableStateOf<Map<String, PaneInfo>>(emptyMap())

    fun archive(panes: List<PaneInfo>) {
        if (panes.isNotEmpty()) archived = archived + panes.associateBy { it.id }
    }

    fun blocked(): List<PaneInfo> = _herd.value.panes.filter { statusOf(it) == AgentStatus.Blocked }

    // Every blocked agent with whatever question the node has published for it,
    // newest movement first. This is what the roadmap called the one Collie product idea worth
    // stealing wholesale, and what a notification tap lands on when more than one agent is waiting.
    //
    // Reads pane state without creating any: asking `pane(id)` here would write into a snapshot
    // state map during composition, which is a recomposition loop rather than a lookup.
    fun triage(): List<TriageItem> = blocked()
        .sortedByDescending { it.updatedAt ?: "" }
        .map { pane -> paneStates[pane.id]?.pending.let { TriageItem(pane, it?.question, it?.id, approvable = it?.terminalOnly != true) } }

    fun status(value: ConnectionStatus) {
        _status.value = value
    }

    fun recordRtt(ms: Double) {
        _localRttMs.value = ms
    }

    // A median over the last few keystrokes rather than the last one, so a single stall does not
    // read as the machine being slow, and a machine that was slow an hour ago does not either.
    private val keystrokes = mutableMapOf<String, ArrayDeque<Long>>()
    private val _keystrokeMs = MutableStateFlow<Map<String, Double>>(emptyMap())
    val keystrokeMs: StateFlow<Map<String, Double>> = _keystrokeMs.asStateFlow()

    fun echoed(paneId: String, ms: Long) {
        val node = nodeOfPane(paneId)
        val window = keystrokes.getOrPut(node) { ArrayDeque() }
        window.addLast(ms)
        while (window.size > KEYSTROKE_WINDOW) window.removeFirst()
        val sorted = window.sorted()
        _keystrokeMs.value += node to sorted[sorted.size / 2].toDouble()
    }

    // Only for a pane that is actually on screen: creating one here would announce a lost
    // keystroke against a pane nobody is looking at.
    fun noteInput(paneId: String, delivered: Boolean) {
        val pane = paneStates[paneId] ?: return
        if (delivered) pane.noteDelivered() else pane.noteUndelivered()
    }

    fun noteUpload(paneId: String, id: String?, going: Boolean) {
        if (id != null) paneStates[paneId]?.files?.uploading(id, going)
    }

    fun refuseFile(paneId: String, id: String, reason: String) {
        paneStates[paneId]?.files?.refuse(id, reason)
    }

    // The node's socket plane reporting a pane doing things is only evidence about that pane's
    // stream if this client is actually watching it — so it is counted against the panes there is
    // a `PaneState` for, which is the set that has a grid on screen to be wrong. Creating one here
    // would accuse a pane nobody has open.
    private fun noteMovement(before: Herd) {
        if (paneStates.isEmpty()) return
        val was = before.panes.associateBy { it.id }
        for (after in _herd.value.panes) {
            val pane = paneStates[after.id] ?: continue
            val old = was[after.id] ?: continue
            if (paneMoved(old, after)) pane.noteMoved()
        }
    }

    // Leaving a pane stops the node's pump (`unwatch` drops the handle), so the turns already
    // drawn stop being confirmed by anything. Re-opening the pane builds a fresh pump that has to
    // resolve, fold and page before it can say what the conversation is now — and until it does,
    // what is on screen is a memory rather than a reading.
    fun noteConversationUnconfirmed(pane: String) {
        paneStates[pane]?.convoConfirmed = false
    }

    // Leaving a pane is also the one safe moment to let go of its transcript: nothing is drawing
    // it, so nothing can race the fetch that brings it back. A pane held its whole conversation
    // for the life of the app — 1053 turns and ~3.7 MB retained on the web for one four-hour pane,
    // times every tile the mosaic watches — and every turn of it is one `convo.load` away.
    fun releaseConversation(pane: String) {
        noteConversationUnconfirmed(pane)
        paneStates[pane]?.pruneConversation()
    }

    fun forgetQuestion(pane: String) {
        paneStates[pane]?.pending = null
    }

    fun markStale() {
        publish(_herd.value.copy(stale = true))
        paneStates.values.forEach { it.markStale() }
    }

    // `stream_unavailable` is the one refusal nobody did anything to earn, and the one that has an
    // end nothing else announces: the node has no frame meaning "never mind", so the herd entry
    // clearing is the recovery signal. Every other code stays until it is dismissed, because every
    // other code is an answer to something the operator asked for.
    //
    // `node_offline` on a relayed pane is the same shape and was missing from it. The hub now
    // watches the pane again when its peer rejoins the herd, so the grid comes back on its own —
    // and a red strip still saying the node left, over a pane that is moving, is the lie the
    // recovery was added to stop.
    private fun dropRepairedFault() {
        val failure = _failure.value ?: return
        val node = failure.node?.let { id -> herdNow.nodes.firstOrNull { it.id == id } }
        val repaired = when (failure.code) {
            "stream_unavailable", "node_offline" -> failure.pane?.let { paneInfo(it)?.detail == null } ?: node?.isServing

            // A node that has just started refuses a pane it has yet to find, then watches it.
            "unknown_pane" -> failure.pane?.let { paneInfo(it) != null }

            "herdr_unavailable" -> node?.online

            else -> null
        }
        if (repaired == true) _failure.value = null
    }

    fun accept(msg: ServerMsg) {
        when (msg) {
            is ServerMsg.Hello -> {
                _hello.value = msg
                // A greeting is a socket this client has not spoken on before, and pen ids are
                // only ever promised for the life of one. Every grid on screen is repainted from
                // this connection's own `grid.reset`; until one arrives the ids they hold name
                // nothing, and the default ground is the honest answer for a pen nobody has sent.
                styles.reset()
                Snapshot.withMutableSnapshot {
                    role = msg.role
                    roleNote = null
                }
                _status.value = ConnectionStatus.Live(msg.role)
            }

            is ServerMsg.RoleChanged -> {
                // One change, not two. Written a statement apart, a reader watching for the role
                // to move landed between them 31% of the time and saw the new role with no notice
                // beside it — which is a demotion that took the operator's buttons away and never
                // said why.
                Snapshot.withMutableSnapshot {
                    if (msg.role != role) {
                        role = msg.role
                        roleNote = roleNoteFor(msg.role)
                    }
                }
                _status.value = ConnectionStatus.Live(msg.role)
            }

            is ServerMsg.Herd -> {
                val before = _herd.value
                publish(Herd(msg.nodes, msg.panes, stale = false, known = true))
                noteMovement(before)
                dropRepairedFault()
            }

            is ServerMsg.HerdPatch -> {
                val before = _herd.value
                publish(_herd.value.applyPatch(msg))
                noteMovement(before)
                dropRepairedFault()
            }

            is ServerMsg.Styles -> styles.append(msg.from, msg.styles)

            is ServerMsg.GridReset -> pane(msg.pane).applyReset(msg)

            is ServerMsg.GridPatch -> pane(msg.pane).applyPatch(msg)

            is ServerMsg.Scrollback -> pane(msg.pane).applyScrollback(msg)

            // A page merges by id, which is what lets `convo.load` prepend older slices of the
            // same transcript — and what leaves a conversation the pane has left sitting under
            // the one it moved to. `fresh` is the node saying this page is a different
            // transcript in a case where it cannot name the turns to withdraw: a socket it has
            // never seen, because this client reconnected or that node restarted.
            is ServerMsg.Convo -> pane(msg.pane).let { pane ->
                // A page naming a sub is a conversation the pane's agent *launched*, and it is
                // the one page that must never reach `turns`: those ids belong to another
                // transcript, and a reader would be shown a subagent's words as this pane's own
                // reply. `fresh` is set on every one of them, so routing it here would clear the
                // pane's transcript and replace it outright.
                if (msg.sub != null) {
                    pane.applySubConvo(msg)
                } else {
                    // A fresh page is a different transcript, and the search that named turns in
                    // the last one cannot aim at anything in this one.
                    if (msg.fresh) {
                        pane.turns.clear()
                        pane.convoFound = null
                    }
                    pane.applyConvo(msg)
                }
            }

            is ServerMsg.ConvoTurn -> pane(msg.pane).applyConvoTurn(msg)

            is ServerMsg.ConvoFacets -> pane(msg.pane).applyFacets(msg)

            is ServerMsg.ConvoComposer -> pane(msg.pane).applyComposer(msg)

            // The conversation seam's own frames: each one lands on the pane it names and bumps
            // that pane's `convoRevision`, so the view that draws them recomposes. A frame for a pane
            // nobody has open creates its state for the reason `grid.reset` does: the pane is
            // about to be opened, and the state is what the opening sees.
            is ServerMsg.ConvoAbilities -> pane(msg.pane).applyAbilities(msg)

            is ServerMsg.ConvoLive -> pane(msg.pane).applyLive(msg)

            is ServerMsg.ConvoSubLive -> pane(msg.pane).applySubLive(msg)

            is ServerMsg.ConvoThought -> pane(msg.pane).applyThought(msg)

            is ServerMsg.ConvoPiece -> pane(msg.pane).applyPiece(msg)

            is ServerMsg.ConvoTasks -> pane(msg.pane).applyTasks(msg)

            is ServerMsg.ConvoTask -> pane(msg.pane).applyTaskOutput(msg)

            is ServerMsg.ConvoState -> pane(msg.pane).applyState(msg)

            is ServerMsg.ConvoTrouble -> pane(msg.pane).applyTrouble(msg)

            is ServerMsg.ConvoSession -> pane(msg.pane).applySession(msg)

            is ServerMsg.ConvoControls -> pane(msg.pane).applyControls(msg)

            is ServerMsg.ConvoActions -> pane(msg.pane).applyActions(msg)

            is ServerMsg.ConvoLimits -> pane(msg.pane).applyLimits(msg)

            is ServerMsg.ConvoContext -> pane(msg.pane).applyContext(msg)

            is ServerMsg.ConvoSuggested -> pane(msg.pane).applySuggested(msg)

            is ServerMsg.ConvoActed -> pane(msg.pane).applyActed(msg)

            is ServerMsg.Pending -> pane(msg.pane).pending = msg.takeIf { it.question != null }

            is ServerMsg.Prefs -> _prefs.value = _prefs.value + msg.panes

            is ServerMsg.FleetBook -> _book.value = msg

            is ServerMsg.Approvals -> _approvals.value = msg.items

            is ServerMsg.Noticed -> _notices.tryEmit(msg.notice)

            is ServerMsg.PullsTold -> _pulls.tryEmit(msg.pulls)

            // Drawn where the output would have been, on the sheet that asked for it.
            is ServerMsg.Failure -> if (msg.pane?.let { paneStates[it] }?.let { it.refuseFollow(msg.code) || it.refuseSub(msg.code, msg.message) } != true) {
                _failure.value = msg
                // Read without creating: a refusal about a pane nobody has open is not news about
                // any grid on screen.
                msg.pane?.let { paneStates[it] }?.let { pane ->
                    pane.refusal = msg.message
                    pane.files.refuseSending(msg.message)
                    pane.refuseSaying(msg.message)
                }
                if (msg.code == "stream_unavailable") {
                    msg.pane?.let { paneStates[it]?.noteStreamStopped() }
                }
            }

            is ServerMsg.Found -> _found.value = msg

            // Read without creating, like a refusal: an answer about a pane nobody has open is
            // not news about any transcript on screen.
            is ServerMsg.ConvoFound -> paneStates[msg.pane]?.convoFound = msg

            is ServerMsg.Pasted -> paneStates[msg.pane]?.let { pane -> pane.files.answered(msg)?.let(pane.mirror::placed) }

            // A visit is nobody's press, and an answer to it would close the sheet waiting on one.
            is ServerMsg.Managed -> if (msg.op != ManageOp.HerdVisit.OP) {
                if (msg.op.startsWith("claude.hooks.")) {
                    val _ = paneStates.values.any { it.hooks.acked(msg) }
                }
                _managed.value = msg
                _acks.tryEmit(msg)
            }

            is ServerMsg.Visits -> _visits.tryEmit(msg)

            is ServerMsg.HoldLost -> _holdsLost.tryEmit(msg.pane)

            is ServerMsg.Copied -> _copied.tryEmit(msg)

            is ServerMsg.DockerDetail, is ServerMsg.DockerError -> _docker.tryEmit(msg)

            is ServerMsg.NodeCaps -> _nodeCaps.value = _nodeCaps.value + (msg.node to msg)

            is ServerMsg.Pong, is ServerMsg.PasteMore, is ServerMsg.PasteStop -> Unit

            // Read without creating: a send is only ever held on a pane somebody has open.
            is ServerMsg.ConvoHeard -> paneStates[msg.pane]?.let { it.sends.acknowledged(msg.text, it.turns) }

            is ServerMsg.ConvoSaid -> paneStates[msg.pane]?.subOrNull(msg.sub)?.sends?.said(msg.id, msg.ok, msg.text)

            is ServerMsg.ConvoInput -> paneStates[msg.pane]?.inputStands(msg)

            is ServerMsg.ClaudeHooks -> pane(msg.pane).hooks.heard(msg)
        }
    }
}

// The node answers `caps` for itself only, and a named session is its own herdr server joining
// the same herd as a node of its own — so one host's reply is the answer for every session it
// runs, matched by the host in the node's *name* because an id is opaque and never a prefix. What
// this must not do is answer for a machine that has not replied: the map holds one entry for as
// long as it takes a hub's peers to answer, and borrowing that one handed a pane on peer B the
// affordances of peer A.
fun capsFor(
    nodeId: String?,
    caps: Map<String, ServerMsg.NodeCaps>,
    herd: Herd,
): ServerMsg.NodeCaps? {
    if (nodeId == null) return null
    caps[nodeId]?.let { return it }
    val host = herd.nodes.firstOrNull { it.id == nodeId }?.host ?: return null
    return caps.values.firstOrNull { answer ->
        herd.nodes.firstOrNull { it.id == answer.node }?.host == host
    }
}

private fun roleNoteFor(role: String): String = when (role) {
    "readonly" -> "This device is now read-only. It still sees every pane; it can no longer type into one."
    else -> "This device can write again. Typing and pane actions are back."
}
