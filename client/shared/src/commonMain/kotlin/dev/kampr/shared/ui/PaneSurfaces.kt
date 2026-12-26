package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Looking
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.AttachmentSlice
import dev.kampr.shared.net.RepoHead
import dev.kampr.shared.net.UploadResult
import dev.kampr.shared.net.UploadSource
import dev.kampr.shared.net.sliceOfWhole
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.SizeMode
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow

// Set on an upright phone's single header row, which has no room for the zoom control: there the
// zoom lives in the pane's actions, and the control shows only while it holds the pane, because a
// hold must be said in the header on the control that releases it (ADR 0013).
val LocalZoomGlyph = staticCompositionLocalOf { false }

// No member has a body here: a surface is wrapped by another on every root, and one the wrapper
// forgot drew nothing in the apps while every test of the surface itself passed.
interface PaneSurfaces {
    @Composable
    fun Terminal(pane: PaneState, info: PaneInfo?, modifier: Modifier)

    @Composable
    fun Conversation(pane: PaneState, info: PaneInfo?, modifier: Modifier)

    // The pane's live grid drawn small: a picture, with nothing in it to press, scroll or hold.
    @Composable
    fun Miniature(pane: PaneState, modifier: Modifier)

    @Composable
    fun KeyRow(pane: PaneState, compact: Boolean, modifier: Modifier)

    // The header carries the zoom control, but only the terminal surface knows what the zoom is.
    @Composable
    fun Zoom(pane: PaneState, modifier: Modifier)

    // Chips in the pane actions sheet for what only the surface on screen can do. `onUsed` closes
    // the sheet, which has to be out of the way of whatever the chip starts.
    @Composable
    fun Tools(paneId: String, onUsed: () -> Unit)

    @Composable
    fun Files(place: FilesPlace, nav: FilesNav, modifier: Modifier)

    // Whether the pane's grid is on screen, which is the only place a scrollback match can be shown.
    fun terminalShown(paneId: String): Boolean
}

// A surface is handed a PaneState, not the connection, so this is how a renderer answers back:
// keystrokes out, and the node's per-device prefs in. Zoom is stored server-side against the
// device, so it follows the operator between browsers.
interface PaneIo {
    fun send(msg: ClientMsg)
    fun prefs(paneId: String): PanePrefs

    // A surface that guards input has to know what is on the other end of it: a pane running an
    // agent is being typed *at*, not driven, and `rm -rf` in a prompt box is prose.
    fun info(paneId: String): PaneInfo? = null

    val readOnly: Boolean get() = false

    // A mosaic cell without the focus refuses what is typed, and takes a file dropped on it.
    val takesDrops: Boolean get() = !readOnly

    // The device's own setting for the destructive-command check; a pane's `confirm` pref
    // overrides it either way.
    val confirmsByDefault: Boolean get() = false

    // How long a keystroke into this pane took to come back as a moved caret.
    fun echoed(paneId: String, ms: Long) = Unit

    // Whether the node behind this pane answers `convo.find`. A verb that owes an answer cannot be
    // offered on a promise the client made itself: a node too old to have it leaves the count
    // waiting for a frame that is never coming. Without it the conversation searches the turns it
    // holds and says that is what it did — which is what every build before this one did silently.
    val searchesTranscript: Boolean get() = false

    // A surface may need to hand the pane over to the other one — a harness with no journal
    // adapter has no conversation to show, and offers the terminal instead of an error.
    fun show(view: PaneView) = Unit

    // ADR 0013's standing hold, asked for and let go of through the *session* rather than straight
    // off the view that wanted it — because a release is a resize. It puts the pane back to the
    // geometry it was found at, so one terminal view leaving the composition and another arriving
    // (which is the whole of a pane switch) wrote a geometry onto the pane being left and another
    // onto the pane being opened, and switching back wrote both again the other way round. See
    // `MatchHolds`, which is where the linger and the already-held rule live.
    //
    // The defaults are the wire, so a surface with no session behind it behaves exactly as the
    // view used to. `linger` is false where the *operator* said so — ticking the switch off is an
    // answer about this pane and is owed the pane back at once — and true where a view merely
    // ended, which is not an answer at all.
    // Answers whether the **node** took the pane, which a session knows and this default cannot:
    // it has nowhere to hear an ack. The surface has to know, because the pane's header says a pane
    // is being held and that sentence has to be true — so the answer here is the old behaviour,
    // for a surface with no session behind it, and `AppState` is the one that waits for the node.
    suspend fun claimMatch(paneId: String, cols: Int, rows: Int, grow: Boolean): Boolean {
        send(ClientMsg.Manage(ManageOp.PaneSize(paneId, cols, rows, if (grow) SizeMode.Grow else SizeMode.Match)))
        return true
    }

    // Whether the node takes `SizeMode.Grow`. One that predates it refuses it as an unknown mode,
    // and a refusal is a strip over the pane on a phone whose operator asked for nothing.
    val growsPanes: Boolean get() = false

    // The width this view wants a native pane re-laid at, or `null` for the pane's own grid.
    fun reflow(paneId: String, cols: Int?) = Unit

    fun releaseMatch(paneId: String, linger: Boolean = true) = send(ClientMsg.Manage(ManageOp.PaneSize(paneId, mode = SizeMode.Release)))

    // The panes whose hold somebody else took, as the node reports them.
    fun holdsLost(): Flow<String> = emptyFlow()

    // The bytes behind a transcript attachment, on demand and over HTTP rather than over the
    // socket: the socket is carrying live terminal frames and a screenshot on it head-of-lines
    // every pane for seconds on a phone link.
    suspend fun attachment(paneId: String, id: String): AttachmentBytes = AttachmentBytes.Failed("This device has no node to fetch it from.")

    // The repository a folder is in, or null where there is none or nobody to say.
    suspend fun repoOf(paneId: String, dir: String): RepoHead? = null

    // `endInclusive` like HTTP's Range. A surface with no ranged route behind it cuts the slice out
    // of the whole, so a viewer reads in slices whatever it is talking to.
    suspend fun range(paneId: String, id: String, start: Long, endInclusive: Long): AttachmentSlice = when (val got = attachment(paneId, id)) {
        is AttachmentBytes.Ok -> sliceOfWhole(got.bytes, got.mime, start, endInclusive)
        is AttachmentBytes.Failed -> AttachmentSlice.Failed(got.reason, got.missing)
    }

    // Streamed from the node to the device's downloads; where it landed, or null if either refused.
    suspend fun download(paneId: String, id: String, name: String): String? = null

    // A URL a media player can be pointed at, or null if the node would not stream it.
    suspend fun streamUrl(paneId: String, id: String): String? = null

    // What a player must send along with that URL, which only the proxy in front of a gated node reads.
    val streamHeaders: Map<String, String> get() = emptyMap()

    suspend fun upload(paneId: String, dir: String, name: String, source: UploadSource, progress: (Long) -> Unit): UploadResult = UploadResult.Failed("This device has no node to send it to.")
}

private object NoPaneIo : PaneIo {
    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String): PanePrefs = PanePrefs()
}

val LocalPaneIo: ProvidableCompositionLocal<PaneIo> = staticCompositionLocalOf { NoPaneIo }

// Chrome floats over the terminal surface rather than sitting above it: the paint fills the
// whole cell, the scrollable content insets under whatever is drawn on top. A surface guesses
// the inset from its own size unless something above it knows better — a mosaic cell's header
// is a third of a screen header's, and a cell full of blank rows is the bug that follows from
// guessing.
// True inside a mosaic cell, where a pane is one thumbnail among several rather than the thing
// being looked at. Two cells on a wide desktop each measure as a desk, and holding a pane at the
// size of a tile in a grid is exactly the write rule 3 forbids — see ADR 0013, whose whole gate is
// "is this window the terminal somebody is working in".
val LocalMosaicCell = staticCompositionLocalOf { false }

@Immutable
data class PaneChrome(val top: Dp, val bottom: Dp = 0.dp)

val LocalPaneChrome: ProvidableCompositionLocal<PaneChrome?> = staticCompositionLocalOf { null }

// The socket's own state, where a pane surface can read it. The conversation needs it and the grid
// does not: a grid that has stopped arriving is visible as a grid that has stopped, while a
// transcript drawn from memory looks exactly like a transcript that is current.
val LocalConnectionStatus: ProvidableCompositionLocal<ConnectionStatus> =
    staticCompositionLocalOf { ConnectionStatus.Idle }

val LocalLooking: ProvidableCompositionLocal<Looking> = staticCompositionLocalOf { Looking() }
