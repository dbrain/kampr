package dev.kampr.shared.wire

import dev.kampr.shared.model.Rest
import dev.kampr.shared.push.Notice
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

@Serializable(with = ColorSpecSerializer::class)
sealed interface ColorSpec {
    data object Default : ColorSpec
    data class Indexed(val v: Int) : ColorSpec
    data class Rgb(val r: Int, val g: Int, val b: Int) : ColorSpec
}

@Serializable
data class Style(
    val fg: ColorSpec = ColorSpec.Default,
    val bg: ColorSpec = ColorSpec.Default,
    val bold: Boolean = false,
    val dim: Boolean = false,
    val italic: Boolean = false,
    val underline: Boolean = false,
    val blink: Boolean = false,
    val reverse: Boolean = false,
    val strike: Boolean = false,
    val hidden: Boolean = false,
    // SGR 58. The default is the text's own colour.
    val ul: ColorSpec = ColorSpec.Default,
)

@Serializable
// `w` is columns per character in `x`, 1 or 2, omitted on the wire when 1. A double-width glyph
// occupies two columns (probe #210) and the client has no Unicode width table to work that out for
// itself, so the node says so; `x` is one code point per cell either way. `m` is what each cell of
// the run is wearing on top of its base —
// combining marks, ZWJ, variation selectors (probe #223) — by position, empty where a cell wears
// nothing and truncated after the last one. It rides beside `x` rather than in it so `x` stays one
// code point per cell and the row is still `sum(codepoints(x) * w)` columns wide.
data class Run(
    val s: Int = 0,
    val x: String = "",
    val l: Int? = null,
    val w: Int = 1,
    val m: List<String> = emptyList(),
)

@Serializable
data class RowDiff(val row: Int, val runs: List<Run> = emptyList())

@Serializable
data class Cursor(val col: Int = 0, val row: Int = 0, val visible: Boolean = true)

// One search hit, positioned in rows from the live row. That coordinate is what makes it portable:
// the node's history indexing and this client's ring indexing are different spaces, and both are
// contiguous and both end on the same row. `text` is the matched row, so a match deeper than the
// ring this client holds can still be listed even though it cannot be scrolled to.
@Serializable
data class FindMatch(
    @SerialName("from_bottom") val fromBottom: Int,
    val col: Int = 0,
    @SerialName("end_from_bottom") val endFromBottom: Int = 0,
    @SerialName("end_col") val endCol: Int = 0,
    val text: String = "",
)

// One turn of the transcript that holds what a `convo.find` was looking for. `turn` is the
// coordinate and the whole point: this client either holds that turn or pages backwards with
// `convo.load` until it does, which is the walk the reader makes by scrolling. `fromEnd` bounds
// that walk and says how far back the hit is before anybody holds it; `text` is the line it
// matched, clipped around the match, so a hit deeper than this client's window can still be read.
@Serializable
data class ConvoMatch(
    val turn: String,
    val role: String = "assistant",
    val at: String? = null,
    @SerialName("from_end") val fromEnd: Int = 0,
    val hits: Int = 1,
    val text: String = "",
)

@Serializable
data class Caps(
    val push: Boolean = false,
    val scrollback: Boolean = false,
    val conversation: Boolean = false,
    val manage: Boolean = false,
    // Defaults to false, which is the whole point: `find` is the one verb on this wire that owes an
    // answer, so a node that does not say it serves one is a node whose find sheet would wait for a
    // frame that never comes. A phone updates on its own schedule and is routinely newer than the
    // node it dials.
    val find: Boolean = false,
    // The transcript search, promised separately from the scrollback one: a node can be new enough
    // to answer `find` and predate this, and reading one for the other is a count that never
    // arrives. Absent means this client searches the turns it holds and says that is what it did.
    @SerialName("convo.find") val convoFind: Boolean = false,
    @SerialName("pane.grow") val paneGrow: Boolean = false,
    @SerialName("herd.order") val herdOrder: Boolean = false,
    @SerialName("herd.tags") val herdTags: Boolean = false,
    @SerialName("herd.visits") val herdVisits: Boolean = false,

    // Absent, a file goes as the one `paste` frame and everything else waits behind it.
    @SerialName("paste.chunk") val pasteChunk: Boolean = false,
    val muffit: Boolean = false,
    // docs/31: `POST /api/forward` is served by the node this client is connected to.
    val forward: Boolean = false,
    // docs/19: a container's detail is pushed after one `docker.watch`; absent, it is asked for.
    @SerialName("docker.watch") val dockerWatch: Boolean = false,
    // docs/16: `notices.watch` is answered.
    val notices: Boolean = false,
    // docs/37: this node answers `prs.list` for its whole herd.
    @SerialName("prs.list") val prsList: Boolean = false,
    // docs/37 §3: and pushes it after one `prs.watch`; absent, it is asked for.
    @SerialName("prs.watch") val prsWatch: Boolean = false,
    // docs/37 §8: this node answers `prs.one` for a branch.
    @SerialName("prs.one") val prsOne: Boolean = false,
    // docs/38: this node keeps the automations of its herd.
    val autos: Boolean = false,
)

// What the client may offer is decided here, never by inspecting the URL: an affordance that
// cannot work must be absent rather than present-and-failing.
@Serializable
data class Security(
    val tier: Int = 0,
    val encrypted: Boolean = false,
    @SerialName("unencrypted_banner") val unencryptedBanner: Boolean = true,
    val passkeys: Boolean = false,
    val push: Boolean = false,
    val installable: Boolean = false,
    val unlocks: List<String> = emptyList(),
)

@Serializable
data class NodeInfo(
    val id: String,
    val name: String = id,
    val kind: String = "peer",
    // Whether this node's *herdr* is up — not whether the node can be reached. See `reachable`.
    val online: Boolean = true,
    @SerialName("rtt_ms") val rttMs: Double? = null,
    @SerialName("herdr_version") val herdrVersion: String? = null,
    // Two nodes in one herd may be running different releases, and a client can only say so if
    // each node names its own; `detail` is why a node is offline, in the node's own words.
    val build: String? = null,
    // The release that supersedes `build`, named by the node it describes. Absent means there is
    // nothing to say — current, or it could not ask, or its operator turned the check off — and
    // all three render the same way, which is not at all.
    val update: String? = null,
    val detail: String? = null,
    // Whether the node process is answering at all. A herdr that is down takes the panes with it
    // and leaves the machine perfectly able to run a fleet command, so anything that asks "can I
    // send this there" asks `isReachable`, never `online`. Null is an older node that never sent
    // it, for which `online` is the only answer available. **Last on purpose**: the artboards
    // build a NodeInfo positionally.
    val reachable: Boolean? = null,
    // Native sessions need no herdr, so `online: false` with this set is a machine still serving.
    val native: Boolean? = null,
    // Whether this node can make muffit sessions (docs/18). Null is a node too old to say, for
    // which only the connected node's `hello.caps.muffit` can answer.
    val muffit: Boolean? = null,
    // False is a node with herdr off, by config or by herdr not being installed there. Null is an
    // older node, for which herdr is as on as it always was.
    val herdr: Boolean? = null,
    // docs/19. Null is no docker source; false is a socket configured and not answering.
    val docker: Boolean? = null,
    @Serializable(with = ContainerList::class) val containers: List<ContainerInfo> = emptyList(),
    // The host that adopted this node into one of its containers, stamped by that host.
    val parent: String? = null,
    // Whether this node starts Claude with no terminal (docs/21). Null is a node too old to.
    val claude: Boolean? = null,
    // Whether this node answers `native.resumable` (docs/25). Null is a node too old to.
    val resume: Boolean? = null,
    // Differs whenever what `native.resumable` would answer does. Null is nothing to resume, or a node too old to say.
    val resumes: Long? = null,
    // Where the hub's operator put this machine among the others.
    val order: Int? = null,
    // The manage ops since 0.1.165 this node takes, by name. Empty is a node too old to.
    val ops: List<String> = emptyList(),
    // How `parent` reaches this node when it is not one of its containers: `ssh`.
    val via: String? = null,
    // docs/31 §5. Empty is unknown as well as none: a node too old to scan sends neither.
    val addrs: List<String> = emptyList(),
    val ports: List<ListenPort> = emptyList(),
    // docs/30 §4: what the hub's operator tagged this machine with. A `#tag` matches every
    // session on it.
    val tags: List<String> = emptyList(),
) {
    val herdrOn: Boolean get() = herdr != false

    // The fallback is not `online`. A local node is answering by construction — it is the socket
    // this device is talking over, and a node that could not answer would not be in this frame —
    // so its *herdr* being down is no evidence at all about the node. Reading `online` there
    // refused a cold local host on any node too old to send `reachable`, which is the machine
    // #324/#325 exist for.
    val isReachable: Boolean get() = reachable ?: (kind == "local" || online)

    // `detail` where it is news: a machine that answers has only its herdr's absence to report
    // there, and herdr is the optional extra.
    val trouble: String? get() = detail.takeUnless { isReachable }

    val isServing: Boolean get() = isReachable && (online || native == true || muffit == true)

    // A named session is its own herdr server and joins the herd as its own node, named
    // `<host>/<session>`; the primary session carries the bare host name.
    val host: String get() = name.substringBefore('/')
    val session: String get() = name.substringAfter('/', "default")
}

@Serializable
data class PaneInfo(
    val id: String,
    @SerialName("node_id") val nodeId: String,
    // A pane id carries its workspace but never its tab, so `tab.rename` and `tab.close` are only
    // addressable because the node sends the ids alongside the human-facing labels.
    @SerialName("workspace_id") val workspaceId: String? = null,
    @SerialName("tab_id") val tabId: String? = null,
    val workspace: String? = null,
    val tab: String? = null,
    val cwd: String? = null,
    val label: String? = null,
    // The harness's own name for the session, read off the marker it writes by pid. Generated, so
    // it loses to `label`, which is what the operator typed by hand — the naming template says so
    // and this only has to arrive.
    val title: String? = null,
    val agent: String? = null,
    @SerialName("agent_status") val agentStatus: String = "unknown",
    // Absent until something has measured the PTY: a soft wrap proves a width and the layout rect
    // does not, so an unwatched pane carries no width rather than a wrong one.
    val cols: Int? = null,
    val rows: Int = 24,
    @SerialName("scrollback_rows") val scrollbackRows: Int = 0,
    // The two halves of "can this pane be talked to as a conversation". `hasConversation` is the
    // transcript half — a `convo.load` will answer with a page rather than `not_found` — and
    // `converses` is the adapter half, true from the moment the harness opens. A client offers the
    // view on the second and expects content on the first; gating the view on the transcript hid
    // the conversation for the whole gap between a session starting and its first prompt.
    @SerialName("has_conversation") val hasConversation: Boolean = false,
    val converses: Boolean = false,
    // Clients currently watching this pane, omitted when it is 0 or 1. A hub holds one watch for
    // every client behind it, so this can undercount a relayed pane and never overcounts.
    val watchers: Int? = null,
    @SerialName("updated_at") val updatedAt: String? = null,
    // Why this pane has no picture, in the node's own words — `NodeInfo.detail` one level down. A
    // node reaches herdr over a socket for the model and over a spawned binary for the screens and
    // can have exactly one of them working, which is a right herd and a blank grid for ever. Null
    // is the ordinary state; an empty pane is not a faulted one.
    val detail: String? = null,
    // The foreground job: `cmd` is its process name, `argv` its whole command line, and a pipeline
    // joins its members with ` | `. Absent far oftener than a schema reading suggests and never a
    // fault — a pane at its prompt has no job, and on a machine that sources ble.sh herdr names the
    // shell however busy the pane is (probe #297). `Naming`'s `[…]` is what drops the section.
    val cmd: String? = null,
    val argv: String? = null,
    // Present only on a fleet run, and its presence is what files the pane under the fleet board
    // instead of beside the operator's own workspaces.
    val fleet: FleetInfo? = null,
    // Present only on a Kampr-kept session (docs/17), which herdr neither spawned nor knows about.
    val provider: String? = null,
    @SerialName("session_id") val sessionId: String? = null,
    @SerialName("on_desk") val onDesk: String? = null,
    val detached: Boolean = false,
    @SerialName("size_holder") val sizeHolder: String? = null,
    val exited: NativeExit? = null,
    // Where the pane sits in its tab's split tree (#616), herdr's tab or a group of Kampr sessions
    // split from one another; the tree is rebuilt from every pane's path in `tileTree`.
    val tile: Tile? = null,
    // The name of the container on this pane's node that this pane is a shell into.
    val container: String? = null,
    // What programs reported over OSC 7501 (docs/24). `programError` is the folded state `error`,
    // which `agent_status` cannot say; `program` is the record set, absent while the root is all
    // there is. `programProgress` is the working record the status folds to, the root's included.
    @SerialName("program_error") val programError: Boolean = false,
    @SerialName("program_msg") val programMsg: String? = null,
    val program: List<ProgramRow>? = null,
    @SerialName("program_progress") val programProgress: Int? = null,
    // What the pane's program asked of the mouse and the cursor keys (docs/26). Null where the node
    // cannot know — a herdr pane reports none (#686), and an older node sends none — and a client
    // then chooses by `agent` and `cmd`, which is permanent rather than a migration aid.
    val modes: PaneModes? = null,
    // docs/30's tags, absent on the wire when there are none.
    val tags: List<String> = emptyList(),
    // The ports this pane's process tree listens on (docs/31).
    val ports: List<Int> = emptyList(),
    // Null is a node too old to say.
    @SerialName("created_unix") val createdUnix: Long? = null,
)

@Serializable
data class ListenPort(val port: Int, val pid: Int? = null, val command: String? = null, val web: Boolean? = null) {
    // False is a port that answered something other than HTTP when its node asked: a forward
    // cannot carry it. Null has not said, and is offered.
    val forwardable: Boolean get() = web != false
}

// `mouse` is `none`, `press` (?1000), `drag` (?1002) or `any` (?1003). `mouseSgr` is ?1006,
// `altScroll` ?1007, `appCursor` ?1 and `altScreen` ?1049.
@Serializable
data class PaneModes(
    val mouse: String = "none",
    @SerialName("mouse_sgr") val mouseSgr: Boolean = false,
    @SerialName("alt_scroll") val altScroll: Boolean = false,
    @SerialName("app_cursor") val appCursor: Boolean = false,
    @SerialName("alt_screen") val altScreen: Boolean = false,
) {
    val tracksMouse: Boolean get() = mouse != "none"
}

@Serializable
data class Tile(val group: String, val path: List<Cut> = emptyList())

// `split` is herdr's word, `right` or `down`; `ratio` is the first half's share in thousandths.
@Serializable
data class Cut(val split: String, val ratio: Int, val second: Boolean = false)

@Serializable
data class NativeExit(val code: Int? = null, val signal: Int? = null)

// One OSC 7501 record. The root's `id` is empty and `app` is the one it inherits.
@Serializable
data class ProgramRow(
    val id: String,
    val state: String,
    val kind: String? = null,
    val progress: Int? = null,
    val app: String? = null,
    val title: String? = null,
    val msg: String? = null,
)

// "This pane can be talked to as a conversation", read off both halves. Both move during a session
// and in both directions, so it is asked on every composition rather than at open. Every surface
// that decides whether the conversation exists — the tab, the default view, the reply box, and what
// the grid tells a screen reader — asks this one question, because they had drifted apart: a
// harness that had opened and not yet been prompted was given a tab by one of them and told by
// another that this node could not read it.
val PaneInfo?.talks: Boolean get() = this != null && (converses || hasConversation || !hasTerminal)

val PaneInfo.isMuffit: Boolean get() = provider == MUFFIT

// A Claude with no terminal (docs/21): its node names it `c:<keeper id>` and gives no provider.
val PaneInfo.isHeadlessClaude: Boolean get() = provider == null && id.substringAfter('/').startsWith("c:")

// A muffit session or a headless Claude: its conversation is the whole pane, it has no grid to
// read, size or wait on, and it belongs to its node rather than to herdr.
val PaneInfo.hasTerminal: Boolean get() = !isMuffit && !isHeadlessClaude && !isPast

// A conversation no pane is on, opened from a search (docs/30 §5) and only read. This client's own
// word for it: nothing in a herd carries it.
const val PAST = "past"
val PaneInfo.isPast: Boolean get() = provider == PAST

// A Kampr session running Claude, which its node can continue without the terminal.
val PaneInfo.isTerminalClaude: Boolean get() = provider == "native" && agent == "claude"

const val MUFFIT = "muffit"

// One option a prompt declared for itself.
@Serializable
data class QuestionOption(val key: String, val label: String)

// What a fleet run is asking, as far as anything could tell.
//
// `shape` decides the answer control and nothing else. Failing to recognise a prompt never hides a
// host that is waiting — that half comes from the kernel, not from the wording (probe #334).
@Serializable
data class Question(
    val prompt: String = "",
    val context: List<String> = emptyList(),
    // confirm | numbered | secret | free | screen
    val shape: String = "free",
    val options: List<QuestionOption> = emptyList(),
    @SerialName("default_key") val defaultKey: String? = null,
    // The screen said this host was asking and the kernel did not — set only where `/proc` is
    // closed to the node, which is every command that changes user. Enough to show, not enough to
    // present as a measurement (probe #341).
    val inferred: Boolean = false,
) {
    val isSecret: Boolean get() = shape == "secret"

    // A full-screen program — `vim`, `less`. Its unterminated tail is not a prompt and must not be
    // shown as one; the pane is the interface (probe #340).
    val ownsTheScreen: Boolean get() = shape == "screen"

    val answerable: List<QuestionOption> get() = if (isSecret || ownsTheScreen) emptyList() else options
}

// A fleet run's own state, beside the pane it is served as.
@Serializable
data class FleetInfo(
    val cohort: String,
    // The agent grant that started it (docs/28), which files it under the machine's agents rather
    // than on the fleet board.
    val grant: String? = null,
    // The session label of the agent's socket that started it (docs/28), the cwd `kampr mcp` runs
    // in: two Claudes on one machine share a grant and are told apart by this.
    val label: String? = null,
    val command: String = "",
    // running | waiting | quiet | exited, or idle: an agent's shell at its prompt (docs/28), which is
    // neither running nor asking.
    val state: String = "running",
    val question: Question? = null,
    @SerialName("exit_code") val exitCode: Int? = null,
    val signal: Int? = null,
    @SerialName("quiet_seconds") val quietSeconds: Long? = null,
    // The node cannot read this run's state at all — a command that changes user (probe #332). It
    // will never report anything but `quiet`, and a board that did not say so would let a waiting
    // host look idle.
    val blind: Boolean = false,
    @SerialName("started_unix") val startedUnix: Long = 0,
    val shell: FleetShell? = null,
) {
    val isWaiting: Boolean get() = state == "waiting"
    val isFinished: Boolean get() = state == "exited"
    val isIdle: Boolean get() = state == "idle"
    val isAgents: Boolean get() = grant != null

    // Zero, and no signal. A run the kernel killed is finished and is **not** a success — rounding
    // a death to `0` would report it as a clean upgrade.
    val succeeded: Boolean get() = isFinished && exitCode == 0 && signal == null
    val failed: Boolean get() = isFinished && !succeeded
}

// An agent's shell (docs/28): every prompt it has drawn, its first included, and what the shell
// reported at the latest.
@Serializable
data class FleetShell(val prompts: Int = 0, @SerialName("exit_code") val exitCode: Int? = null)

// One command the node remembers: a run the operator issued, or one they kept.
//
// **No host selection on it, deliberately.** A run reaches every host that can be reached when it
// starts; that set is different next week, and an entry pinning last week's would offer to run
// somewhere that no longer exists. The count it is about to reach is resolved fresh and shown
// before it goes.
@Serializable
data class FleetCommand(
    val id: String,
    val args: List<String> = emptyList(),
    val cwd: String? = null,
    // A name for a saved command. It never replaces the command: a label that hides what will run
    // on every machine in the herd is a trap, so both are always on screen.
    val label: String? = null,
    val at: Long = 0,
) {
    val command: String get() = args.joinToString(" ")
}

@Serializable
data class HerdDelta(
    val nodes: List<NodeInfo> = emptyList(),
    val panes: List<PaneInfo> = emptyList(),
)

// `detail` is what the dialog says the option *means*, and it is the half a label cannot carry:
// the harness writes a description against every option of an `AskUserQuestion` and Kampr used to
// publish the names alone, so answering from a phone was choosing between four words with nothing
// to choose on. `chosen` is whether it is ticked, and only ever moves on a `multi` question.
// `text` is an option answered with words the operator types, which ride on its `answer`.
@Serializable
data class PendingOption(
    val key: String,
    val label: String,
    val detail: String? = null,
    val chosen: Boolean = false,
    val text: Boolean = false,
)

// One input of a form a source asks to be filled. `type` is the schema's own word: string,
// number, integer or boolean.
@Serializable
data class PendingField(
    val name: String,
    val title: String? = null,
    val detail: String? = null,
    val type: String = "string",
    val required: Boolean = false,
    val choices: List<String> = emptyList(),
) {
    val label: String get() = title ?: name

    val described: String get() =
        listOfNotNull(
            title?.let { "$it ($name)" } ?: name,
            type,
            "required".takeIf { required },
            choices.takeIf { it.isNotEmpty() }?.joinToString("|"),
            detail,
        ).joinToString(" · ")
}

// The header of something a transcript mentions but never carries: a pasted screenshot is ~730 KB
// and the socket it would ride on is the one carrying live terminal frames, which it head-of-lines
// for seconds on a phone link. `id` is the handle for `GET /api/attachment/{pane}/{id}`. `kind` is
// an open string and anything unrecognised is a file offered as a download — that rule is what
// lets a node start producing a new kind without a client release.
@Serializable
data class Attachment(
    val id: String,
    val kind: String = "",
    val mime: String? = null,
    val bytes: Long? = null,
    val name: String? = null,
)

// A block the node sent part of, which `convo.whole` asks for the rest of. `shown` is how many bytes
// of its beginning are held, and null on a patch, which is cut inside its lines too. `whole` and
// `grown` are this client's own: all of the rest has come, or some of it.
@Serializable
data class BlockCut(
    val turn: String = "",
    val block: Int,
    val bytes: Long,
    val shown: Long? = null,
    val added: Int? = null,
    val removed: Int? = null,
    val whole: Boolean = false,
    val grown: Boolean = false,
)

val Block.cut: BlockCut? get() = when (this) {
    is Block.Md -> cut
    is Block.Code -> cut
    is Block.Diff -> cut
    else -> null
}

@Serializable(with = BlockSerializer::class)
sealed interface Block {
    data class Md(val text: String, val att: Attachment? = null, val cut: BlockCut? = null) : Block
    data class Code(val lang: String?, val text: String, val role: String? = null, val cut: BlockCut? = null) : Block
    data class Tool(val name: String, val summary: String?, val lines: Int?, val state: String?) : Block
    data class Diff(val path: String?, val text: String, val cut: BlockCut? = null) : Block

    // A conversation this turn launched, offered for opening rather than spoken here. It rides
    // beside the tool card that started it, and its own turns are deliberately not inlined: a
    // client that rendered them here would be saying the pane's agent said what a subagent said.
    // `depth` is the node's word that a launched conversation can launch one of its own.
    data class Sub(
        val id: String,
        val kind: String? = null,
        val title: String? = null,
        val depth: Int? = null,
    ) : Block

    // Thinking, by its size. The words are asked for by `id`, which is absent where there are none
    // to ask for. `running` is this client's own, for a thought still going.
    data class Think(val id: String?, val tokens: Long, val running: Boolean = false) : Block

    data class Unknown(val kind: String) : Block
}

// `kind` is what a turn is where that is not the same question as who filed it: `compact` is the
// harness's own summary of the conversation it dropped, filed under a `user` record with nothing
// but a flag to separate it from a prompt (#259). Additive and open — an unrecognised kind is a
// turn like any other, which is why it is not a third `role`.
@Serializable
data class Turn(
    val id: String,
    val role: String = "assistant",
    val at: String? = null,
    val blocks: List<Block> = emptyList(),
    val kind: String? = null,
    val cut: List<BlockCut> = emptyList(),
) {
    // Each cut on the block it is of, which is where whatever draws the block looks for it.
    internal fun marked(): Turn {
        if (cut.isEmpty()) return this
        val cuts = cut.associateBy { it.block }
        val marked = blocks.mapIndexed { at, block ->
            val cut = cuts[at]?.copy(turn = id, whole = false, grown = false)
            when (block) {
                is Block.Md -> block.copy(cut = cut)
                is Block.Code -> block.copy(cut = cut)
                is Block.Diff -> block.copy(cut = cut)
                else -> block
            }
        }
        return copy(blocks = marked, cut = emptyList())
    }
}

// What the harness wrote down about the session, normalised across the three Kampr serves.
//
// **Every field is optional and only the ones something draws are modelled here.** The node fills
// a facet only where a harness has been *measured* to carry an equivalent, so one with nothing to
// say sends `{}`; and unknown fields are ignored by the wire's own rule, so reading a further
// facet later costs nothing but adding it here.
@Serializable
data class Facets(
    val queued: List<Queued> = emptyList(),
    val running: List<Running> = emptyList(),
    // The run state the pane's screen shows, for the harnesses whose screen is the only state
    // signal they have. Absent for every other harness, whose status the node gets from the herd.
    val status: String? = null,
    val model: String? = null,
)

// A piece of work the harness launched and has not been told is over: a subagent, or a command it
// put in the background.
//
// **This is the difference `working` cannot express.** A pane reports `working` while anything is
// outstanding, so a shell left running an hour ago makes a session that is doing nothing look
// busy — which is the operator's report exactly. The node folds this from the harness's own
// records: a launch is open from its call until a completion notification names it, and a
// background shell's result arrives *at launch* so it is not an ending (#418).
//
// `since` is an instant, not a duration, so the stopwatch runs on this device rather than needing
// a frame per second from the node. `kind` is an open string for the reason a mode is: `agent` and
// `shell` are what Claude Code launches, and a client draws the word it is given.
@Serializable
data class Running(
    val call: String,
    val kind: String = "",
    val name: String? = null,
    val title: String? = null,
    val since: String? = null,
    val task: String? = null,
)

// A prompt the operator has sent that the harness has not started on yet, and the enqueue stamp
// where it recorded one.
//
// The node folds this from the harness's own queue records rather than guessing at it — four
// operations, not the two an enqueue/remove pair suggests, because an ordinary delivery leaves a
// `dequeue` carrying no content at all and the head has to be taken by position (#320). So it is
// what the *harness* is waiting on and not what this client happens to have typed: a prompt sent
// from the desk, or from another phone, is in here too.
@Serializable
data class Queued(val text: String, val at: String? = null)

// `served` is whether this node reaches that session as a node of its own — a session can be
// running and unserved, and a pane on one will never appear in the herd. True by default: a node
// that says nothing, or a peer relayed through a hub on an older build, must not be drawn as
// unreachable.
@Serializable
data class SessionInfo(
    val name: String,
    val running: Boolean = false,
    val served: Boolean = true,
)

// The conversation seam's own vocabulary (docs/21, Phase 2a): the words a source uses to say
// what it can do, and the shapes its frames carry. Every list is an open set of words, and a
// client draws only what the source declared — a piece with nothing to show takes no room.
//
// `BTreeSet` on the Rust side, so the order is the sorted one; the lists here are read as sets
// in practice (`"queuenext" in abilities.input`) and are never indexed by position.
@Serializable
data class Abilities(
    val input: List<String> = emptyList(),
    val steer: List<String> = emptyList(),
    val asks: List<String> = emptyList(),
    val streams: List<String> = emptyList(),
    val facts: List<String> = emptyList(),
    val lifecycle: List<String> = emptyList(),
)

val Abilities.canQueue: Boolean get() = "queuenext" in input
val Abilities.canSendNow: Boolean get() = "sendnow" in input
val Abilities.canSlash: Boolean get() = "slash" in input
val Abilities.canMention: Boolean get() = "mention" in input
val Abilities.canInterrupt: Boolean get() = "interrupt" in steer
val Abilities.canUnqueue: Boolean get() = "unqueue" in input
val Abilities.canMessageWorkers: Boolean get() = "workers" in input

// A source that declares no input of its own is one whose terminal takes the typing, and a file
// goes there as its path; one that declares input takes a file only where it says `files` or
// `images`.
val Abilities.canAttach: Boolean get() = input.isEmpty() || "files" in input || "images" in input

object AbilityWords {
    // The facts a pane's header details can draw from. A source that declares none of these has
    // nothing to show there, and a line with nothing to show takes no room.
    val FACTS_DRAWN: Set<String> = setOf("account", "billing", "limits", "context")
}

// The turn as it is being written: the text so far and the tool calls as their arguments
// arrive. Sent on the streaming edge while a turn runs and withdrawn by the recorded turn, so a
// client holds it and re-holds it with every revision rather than appending it.
@Serializable
data class LiveTurn(
    val text: String = "",
    val thinking: Long? = null,
    val tools: List<LiveTool> = emptyList(),
    // What `convo.think` asks for the words of the thinking by.
    val thought: String? = null,
)

@Serializable
data class LiveTool(val id: String, val tool: String, val args: String = "", val state: String = "")

// A task the source is running. `kind` is an open string for the reason a mode is: `agent`,
// `shell` and `monitor` are what the sources launch, and a client draws the word it is given.
// `parent` names the task a subagent's own shell runs under, and `backgrounded` says the source
// set it aside rather than the operator.
@Serializable
data class Task(
    val id: String,
    val kind: String = "",
    val call: String? = null,
    val parent: String? = null,
    val title: String? = null,
    val since: String? = null,
    val backgrounded: Boolean = false,
    val state: String = "running",
)

// How a watched task ended, with the summary it gave. Arrives once, on the `convo.task` frame
// that carries it.
@Serializable
data class TaskEnd(val ok: Boolean, val summary: String? = null)

// What is wrong with the pane right now, in the source's words. `null` is how a trouble clears,
// so the frame is sent with an explicit null rather than omitted. `status` is the source's own
// word for where the trouble stands (retrying, held, ended).
@Serializable
data class Trouble(
    val kind: String = "",
    val text: String = "",
    val status: String = "",
    val retry: TroubleRetry? = null,
    val fix: TroubleFix? = null,
)

@Serializable
data class TroubleRetry(val attempt: Int, val of: Int, @SerialName("in_ms") val inMs: Long)

// What the operator can do about a trouble. serde's own spelling, carried through by
// `TroubleFixSerializer`: a unit fix is the bare word ("login") and a waiting one is the tagged
// object {"wait":{"until":...}}.
@Serializable(with = TroubleFixSerializer::class)
sealed interface TroubleFix {
    @Serializable
    @SerialName("login")
    data object Login : TroubleFix

    @Serializable
    @SerialName("wait")
    data class Wait(val until: String) : TroubleFix

    @Serializable
    @SerialName("billing")
    data object Billing : TroubleFix
}

// What the harness wrote down about the *session* rather than about any one turn. `billing` is
// always present: where this session's usage is billed is what the safeguards guard, and a
// client that draws a session without saying who pays is the surprise the whole feature exists
// to prevent.
@Serializable
data class SessionFacts(
    val id: String,
    val cwd: String? = null,
    val title: String? = null,
    val model: String? = null,
    val mode: String? = null,
    val version: String? = null,
    val account: String? = null,
    val billing: Billing = Billing(),
    val started: String? = null,
)

@Serializable
data class Billing(val provider: String? = null, val key: String? = null, @SerialName("rate_limited") val rateLimited: Boolean = false)

// The plan's usage as the provider reports it. `usage` is an open JSON value on purpose: each
// provider counts its limits in its own units, and a client that guessed a shape would be wrong
// the first time a provider grew one. The pane draws what it can say about it and no more.
@Serializable
data class Limits(val plan: String? = null, val usage: JsonElement? = null, @SerialName("resets_at") val resetsAt: String? = null)

@Serializable
data class ContextUse(val used: Long, val total: Long)

// A setting the source listed: the pane draws it from the description and never learns its
// name. `value` is open JSON — a choice is its current word, a toggle a boolean, a number a
// number — and `confirm` is the sentence shown before a change that costs money, which a client
// must show rather than skip.
@Serializable
data class Control(
    val id: String,
    val label: String,
    val kind: String,
    val value: JsonElement? = null,
    val options: List<ControlOption> = emptyList(),
    val group: String? = null,
    val confirm: String? = null,
)

@Serializable
data class ControlOption(val value: String, val label: String, val detail: String? = null)

// A verb the source listed, described: adding something is an action with described
// arguments. `confirm` carries the same sentence it does on a control.
@Serializable
data class Action(
    val id: String,
    val label: String,
    val detail: String? = null,
    val args: List<ArgSpec> = emptyList(),
    val group: String? = null,
    val confirm: String? = null,
)

@Serializable
data class ArgSpec(val name: String, val label: String, val required: Boolean, val options: List<String> = emptyList())

// What the source suggests for a prefix: a command after `/`, a file after `@`.
@Serializable
data class Suggestion(val id: String, val label: String, val detail: String? = null)

// The seam's own answer, where a source takes more than a key and a line: a plan approved, a
// form filled, a question chosen. Externally tagged on the wire (`{"allow": {...}}`), and the
// widened `answer`'s `reply` field — absent is what every answer carried before this, and a
// node that has never heard of the field decodes exactly the frame it decoded before.
@Serializable(with = ReplySerializer::class)
sealed interface Reply {
    @Serializable
    @SerialName("allow")
    data class Allow(val input: JsonElement? = null, val remember: Boolean = false) : Reply

    @Serializable
    @SerialName("deny")
    data class Deny(val message: String? = null) : Reply

    @Serializable
    @SerialName("choose")
    data class Choose(val answers: List<String> = emptyList()) : Reply

    @Serializable
    @SerialName("plan")
    data class Plan(val approve: Boolean, val mode: String? = null, val feedback: String? = null) : Reply

    @Serializable
    @SerialName("form")
    data class Form(val values: JsonElement) : Reply

    @Serializable
    @SerialName("dismiss")
    data object Dismiss : Reply
}

sealed interface ServerMsg {
    data class Hello(
        val protocol: Int,
        val nodeId: String,
        val nodeName: String,
        val build: String,
        val role: String,
        val caps: Caps,
        val security: Security,
    ) : ServerMsg

    // A device demoted or promoted while its socket is open. Not a second `hello`: that is
    // defined as the first message on a connection, and a client reading it as a greeting would
    // re-run everything a greeting means.
    data class RoleChanged(val role: String) : ServerMsg

    data class Herd(val nodes: List<NodeInfo>, val panes: List<PaneInfo>) : ServerMsg

    data class HerdPatch(
        val added: HerdDelta,
        val changed: HerdDelta,
        val removedIds: List<String>,
    ) : ServerMsg

    data class Styles(val from: Int, val styles: List<Style>) : ServerMsg

    data class GridReset(
        val pane: String,
        val cols: Int,
        val rows: Int,
        val rowsData: List<RowDiff>,
        val cursor: Cursor,
        val links: List<String>,
        // On a watch that asked for a reflow only: "on", or why this is the pane's own grid.
        val reflow: String? = null,
    ) : ServerMsg

    data class GridPatch(
        val pane: String,
        val rows: List<RowDiff>,
        val cursor: Cursor?,
        val links: List<String>,
    ) : ServerMsg

    // What a `find` matched over the pane's whole scrollback. `total` counts every match the node
    // found, which is not `matches.size`: the list is capped so one keystroke cannot become
    // hundreds of round trips on the node's side, and a client shows "3 of 400" without holding
    // four hundred rows.
    data class Found(
        val pane: String,
        val query: String,
        val matches: List<FindMatch>,
        val total: Int,
        val current: Int?,
    ) : ServerMsg

    // What a `convo.find` matched over the pane's whole transcript, which is not what this client
    // holds: a conversation opens on a page of forty and pages backwards as the reader reaches the
    // top. `total` is every matching turn the node found and `matches` is a capped list of them,
    // newest first — the end the reader stands at and the direction paging goes.
    data class ConvoFound(
        val pane: String,
        val query: String,
        val matches: List<ConvoMatch>,
        val total: Int,
    ) : ServerMsg

    // Where a paste sent with `typed = false` landed, or why it did not. `text` is what the reply
    // carrying it says for it, which is the node's call (a bracketed paste for muffit's TUI).
    data class Pasted(
        val pane: String,
        val id: String?,
        val path: String? = null,
        val text: String? = null,
        val refused: String? = null,
    ) : ServerMsg

    // A program in the pane copied, sent to the device last used on it. No `text` is more than the
    // wire carries.
    data class Copied(val pane: String, val text: String?, val bytes: Long) : ServerMsg

    // docs/36 §3: when each pane was last looked at, all of them after a greeting and then only what moved.
    data class Visits(val at: Map<String, Long>, val rests: List<Rest>? = null) : ServerMsg

    data class Scrollback(
        val pane: String,
        val fromTop: Int,
        val rows: List<RowDiff>,
        val totalRows: Int,
        val complete: Boolean,
        val capped: Boolean,
        // Which run of rows this document belongs to. Rows held from an older era are not this
        // one's ancestors however adjacent the indices look — a ring the node discarded and filled
        // again serves its refill exactly where a tail would land (probe #498) — so they are
        // thrown away rather than appended to. Additive: absent is era zero, which is what a node
        // that never sends it and every build before this one both mean.
        val era: Int = 0,
    ) : ServerMsg

    data class Convo(
        val pane: String,
        val cursor: String?,
        val more: Boolean,
        val turns: List<Turn>,
        // This page is the pane's whole conversation, and anything else held for the pane belongs
        // to a transcript that has been left. Absent on the pages `convo.load` answers with —
        // older slices of the same transcript, which merge. Additive: a node that never sends it
        // gets the merging behaviour every build before it had.
        val fresh: Boolean = false,
        // Whose conversation this page is. Absent is the pane's own, which is every page any
        // build before this one ever saw; present names the handle a `sub` block carried, and a
        // page carrying it must never reach the pane's own turns.
        val sub: String? = null,
    ) : ServerMsg

    // `sub` names a launched conversation these turns belong to, absent for the pane's own. A
    // subagent's transcript grows while it runs, so what a reader opened keeps arriving instead of
    // going stale until they close and re-open it.
    data class ConvoTurn(val pane: String, val turns: List<Turn>, val sub: String? = null) : ServerMsg

    // What the harness wrote down about the *session* rather than about any one turn.
    //
    // **The newest one is the whole of it**, replacing whatever is held rather than merging into
    // it: the node folds the queue on the transcript's tail and republishes when it moves, and a
    // merge would leave a prompt the harness has already taken up standing for ever — which is
    // the defect the node's own fold was written to avoid (#320).
    data class ConvoFacets(val pane: String, val facets: Facets) : ServerMsg

    // The line the operator has half-typed at the pane's own keyboard and has not sent.
    //
    // **`input` appends to it.** Herdr's `pane.send_text` adds to whatever is already on the line,
    // so a sentence begun at the desk and a reply sent from here submit as one run-on line — and
    // until this frame existed nothing here had ever shown the first half of it.
    //
    // Not the live turn: that one is the message the *harness* is painting, this one is what a
    // *person* left in the box. `text == null` is an empty composer and takes the strip down, the
    // same shape `pending` uses for a question that has been answered.
    //
    // `clear` is the keystroke the node measured to empty *this harness's* composer, and the three
    // do not agree on it — so it is carried rather than looked up here, and a harness that sends
    // none is one whose takeover is not offered at all rather than guessed at.
    //
    // `caret` and `keys` come only with a box that is drawn with the caret in it, empty or not:
    // where the pane's caret sits, in characters into `text`, and the keys the node measured to
    // edit that harness's box. The reply box types into the pane only while `keys` is present.
    data class ConvoComposer(
        val pane: String,
        val text: String?,
        val clear: String?,
        val caret: Int? = null,
        val keys: EditKeys? = null,
    ) : ServerMsg

    // question == null clears the prompt; there is no separate "resolved" message.
    data class Pending(
        val pane: String,
        val question: String?,
        val options: List<PendingOption>,
        val source: String,
        // The dialog's own two-word title, where it draws one.
        val header: String? = null,
        // Whether it takes several answers at once. **It changes what a press means** — on a
        // single-answer question a digit answers and the dialog closes, and here the same digit
        // ticks a box and the dialog stays up until something commits it (#421) — so a client that
        // ignores this offers a press that looks like an answer and is not.
        val multi: Boolean = false,
        // What the request would act on — a command, a path, a URL — where the node knows it.
        val context: String? = null,
        // The question's own handle, where the node has one: an answer carries it back so a press
        // made on a question that has since been replaced is refused rather than taken.
        val id: String? = null,
        // permission, question, plan or form, where the node knows. An open string.
        val kind: String? = null,
        val fields: List<PendingField> = emptyList(),
    ) : ServerMsg {
        // An MCP server's form: Claude would block its own form if Kampr held it, so the node
        // publishes it with nothing to press.
        val terminalOnly: Boolean get() = source == "hook" && options.isEmpty()

        // A form answered from here: its `1` is sent with the values of its fields.
        val form: Boolean get() = kind == "form" && fields.isNotEmpty()

        // What it acts on: its context, or a form's fields one per line.
        val described: String? get() = context ?: fields.takeIf { it.isNotEmpty() }?.joinToString("\n") { it.described }
    }

    // The harness took this prompt (Claude's `UserPromptSubmit`, #631), seconds before its record.
    data class ConvoHeard(val pane: String, val text: String) : ServerMsg

    data class ConvoSaid(val pane: String, val sub: String, val id: String, val ok: Boolean, val text: String? = null) : ServerMsg

    // `state` is an open string: a value this client does not know moves nothing.
    data class ConvoInput(val pane: String, val id: String, val state: String, val text: String? = null) : ServerMsg

    // docs/12 W11. `state` is an open string: a value this client does not know is offered nothing.
    data class ClaudeHooks(
        val pane: String,
        val state: String,
        val scope: String? = null,
        val ask: Boolean = false,
        val project: String? = null,
    ) : ServerMsg

    data class Managed(
        val op: String,
        val ok: Boolean,
        val id: String?,
        // The correlation token the op was sent with, echoed verbatim. Absent unless the caller
        // asked for one: `id` names what an op *created*, so an op that creates nothing acked
        // with nothing tying it to the ask, and a claim in flight could not be told from anybody
        // else's answer.
        val rid: String? = null,
        val code: String? = null,
        val message: String? = null,
        val layout: JsonObject? = null,
        // `pane.size`'s answer to whether a controller is now held on the pane. A `grow` the pane
        // did not need is `ok` and not held.
        val held: Boolean? = null,
        // `docker.detail`'s answer (docs/19).
        val detail: JsonObject? = null,
        // `claude.resumable`'s answer: the conversations on disk, newest first.
        val resumable: List<StoredConversation>? = null,
        // `native.resumable`'s, under the same key: commands a boot left (docs/25).
        val resumeRecords: List<ResumeRecord>? = null,
        val worktrees: List<Worktree>? = null,
        // `mcp.install`'s answer: false when Claude on that node already had it.
        val installed: Boolean? = null,
        // `history.list`'s answer (docs/30), newest first, and whether more lie past its end.
        val history: List<HistoryEntry>? = null,
        val more: Boolean? = null,
        // A search's. `stopped` says why the node gave up early, and `unread` how many
        // conversations it answered without, which it is reading now.
        val hits: List<SearchHit>? = null,
        val total: Int? = null,
        val stopped: String? = null,
        val unread: Int? = null,
        // `git.commit`'s answer, and `git.pr`'s (docs/33).
        val sha: String? = null,
        val url: String? = null,
        // `away.digest`'s and `away.summary`'s (docs/35).
        val agents: List<AwayAgent>? = null,
        val summary: AwaySummary? = null,
        // `prs.list`'s (docs/37).
        val pulls: Pulls? = null,
        // `prs.one`'s, and null where the branch has none.
        val pull: BranchPull? = null,
        // `auto.list`'s, `auto.about`'s and `auto.try`'s, and the session `auto.now` or `auto.run`
        // started (docs/38).
        val autos: Autos? = null,
        val about: AutoAbout? = null,
        val would: List<AutoWould>? = null,
        val pane: String? = null,
        // Why `auto.run` has not started it yet, in the words of the queue's own `why`.
        val queued: String? = null,
    ) : ServerMsg

    // Somebody else took a pane this session was holding at a view's size (ADR 0013).
    data class HoldLost(val pane: String) : ServerMsg

    // `nativeAgents` is what `agent.start` can run as a Kampr session; null is a node too old to
    // start one without herdr.
    data class NodeCaps(
        val node: String,
        val agentKinds: List<String>,
        val sessions: List<SessionInfo>,
        val nativeAgents: List<String>? = null,
    ) : ServerMsg

    // `node` is what the node is about when it is about a node rather than a pane, and it is the
    // only thing that lets this half tell a fault from an interruption: a node going unreachable
    // used to arrive with no subject at all, so every client showed it over whatever screen was
    // open and a node nobody was looking at interrupted a pane on a different one.
    data class Failure(
        val code: String,
        val message: String,
        val pane: String?,
        val node: String? = null,
    ) : ServerMsg

    data class Prefs(val panes: Map<String, PanePrefs>) : ServerMsg

    // The node's fleet book, pushed unasked as the fourth frame of the greeting and again after
    // every change. It belongs to the *node* rather than to this device, which is the whole point:
    // the operator's phone and their desktop are two device rows in the node's own store, so a
    // book kept the way `prefs` is kept would be empty on whichever one they picked up second.
    data class FleetBook(
        val recent: List<FleetCommand> = emptyList(),
        val saved: List<FleetCommand> = emptyList(),
    ) : ServerMsg

    // Every approval for a full device, an agent's own for an agent, replaced whole on each frame.
    data class Approvals(val items: List<Approval>) : ServerMsg

    data class Noticed(val notice: Notice) : ServerMsg

    data class PullsTold(val pulls: Pulls) : ServerMsg

    data class Pong(val n: Int) : ServerMsg

    // How many more chunks of a `PasteOpen` the node will take, and that it wants no more of it.
    data class PasteMore(val rid: Int, val n: Int) : ServerMsg

    data class PasteStop(val rid: Int) : ServerMsg

    // docs/19: what moved in a watched container, under the `rid` its `docker.watch` carried.
    data class DockerDetail(val rid: Int, val detail: JsonObject) : ServerMsg

    // The watch under `rid` has ended; `unsupported` is a node that answers only when asked.
    data class DockerError(val rid: Int, val code: String, val message: String) : ServerMsg

    // --- The conversation seam's frames (docs/21 Phase 2a). All additive: a node that never
    // sends them leaves a client exactly where it was, and a client that ignores them (this one
    // before this build) keeps working against a node that does.

    // What a conversation can do, as the source says it: a control the client does not draw is
    // an ability the source does not declare.
    data class ConvoAbilities(val pane: String, val abilities: Abilities) : ServerMsg

    // The turn as it is being written: the text so far and the tool calls as their arguments
    // arrive. Sent on the streaming edge while a turn runs and withdrawn by the recorded turn.
    data class ConvoLive(val pane: String, val live: LiveTurn) : ServerMsg

    // The same of a launched conversation, while this client has it open.
    data class ConvoSubLive(val pane: String, val sub: String, val live: LiveTurn) : ServerMsg

    // Words of a thought this client opened. `start` replaces what is held.
    data class ConvoThought(
        val pane: String,
        val sub: String?,
        val id: String,
        val start: Boolean,
        val text: String,
    ) : ServerMsg

    // Part of a cut block, from byte `at`. `next` is where the one after begins, null on the last.
    data class ConvoPiece(
        val pane: String,
        val sub: String?,
        val turn: String,
        val block: Int,
        val at: Long,
        val text: String,
        val next: Long?,
        val gone: Boolean = false,
    ) : ServerMsg

    data class ConvoTasks(val pane: String, val tasks: List<Task>) : ServerMsg

    // A watched task's output, as it arrives. `ended` is null while it runs and names the end
    // once, with the summary the task gave.
    data class ConvoTask(
        val pane: String,
        val id: String,
        val at: Long,
        val text: String,
        // The text is the beginning of what the node serves, and replaces what is held.
        val start: Boolean = false,
        val ended: TaskEnd? = null,
    ) : ServerMsg

    // The seam's own word for what the pane is doing: `idle`, `running`, `waiting`, `paused`,
    // `ended`. An open string on the wire, for the reason a mode is.
    data class ConvoState(val pane: String, val state: String) : ServerMsg

    // `trouble == null` is how a trouble clears.
    data class ConvoTrouble(val pane: String, val trouble: Trouble?) : ServerMsg

    data class ConvoSession(val pane: String, val facts: SessionFacts) : ServerMsg

    data class ConvoControls(val pane: String, val controls: List<Control>) : ServerMsg

    data class ConvoActions(val pane: String, val actions: List<Action>) : ServerMsg

    data class ConvoLimits(val pane: String, val limits: Limits) : ServerMsg

    data class ConvoContext(val pane: String, val context: ContextUse) : ServerMsg

    // What the source suggests for a prefix a client is typing: `kind` is `commands` for a `/`
    // and `files` for a `@`.
    data class ConvoSuggested(
        val pane: String,
        val kind: String,
        val query: String,
        val items: List<Suggestion>,
    ) : ServerMsg

    // What an action the client sent did, and what it said back.
    data class ConvoActed(
        val pane: String,
        val action: String,
        val ok: Boolean,
        val text: String? = null,
    ) : ServerMsg
}

@Serializable
data class PanePrefs(val values: Map<String, String> = emptyMap()) {
    val zoom: Float? get() = values["zoom"]?.toFloatOrNull()
    val view: String? get() = values["view"]
    val confirm: Boolean? get() = values["confirm"]?.let { it == "on" }

    // Three states, and the third is the point: `null` means the operator has never said, so the
    // viewport decides (ADR 0013). A default that overrode an answer already given would be the
    // surprise the whole feature is shaped around avoiding.
    val matchView: Boolean? get() = values["match"]?.let { it == "on" }

    // Three states for the same reason as `match`: `null` lets the view decide.
    val reflow: Boolean? get() = values["reflow"]?.let { it == "on" }
}

sealed interface ClientMsg {
    // `reflow` asks for a native pane re-laid at this many columns, without touching its PTY.
    data class Watch(
        val pane: String,
        val scrollback: Boolean = true,
        val conversation: Boolean = true,
        val reflow: Int? = null,
    ) : ClientMsg

    data class Unwatch(val pane: String) : ClientMsg

    // docs/16: the push payloads down this socket, for a client that raises its own.
    data object NoticesWatch : ClientMsg

    data object NoticesUnwatch : ClientMsg

    data object PullsWatch : ClientMsg

    data object PullsUnwatch : ClientMsg

    data class DockerWatch(val rid: Int, val node: String, val id: String) : ClientMsg

    data class DockerUnwatch(val rid: Int) : ClientMsg

    // `typed` is input from the grid, typed by someone looking at where it lands, and the node
    // never holds it for a harness still booting; a reply leaves it off and is held (#535).
    // `paste` marks a text that is one bracketed paste: the pane's node frames it again for the
    // program there, and a node that predates the mark writes it framed as sent.
    // `id` is the message's own, minted here so an `input.unqueue` can name it, and `queue` is
    // the wire's `when`: `next` waits behind the running turn. Both only on a conversation source.
    data class InputText(
        val pane: String,
        val text: String,
        val typed: Boolean = false,
        val paste: Boolean = false,
        val id: String? = null,
        val queue: String? = null,
    ) : ClientMsg

    data class InputUnqueue(val pane: String, val id: String) : ClientMsg

    data class InputB64(val pane: String, val b64: String) : ClientMsg

    data class InputKeys(val pane: String, val keys: List<String>, val typed: Boolean = false) : ClientMsg

    data class Answer(val pane: String, val key: String, val id: String? = null, val text: String? = null, val reply: Reply? = null) : ClientMsg

    // Commits a question that takes several answers, once the ones wanted are ticked. A frame of
    // its own rather than a flag on `answer`, because `answer`'s key is required and reinterpreting
    // a field every installed node already reads is the one thing this wire does not do. The keys
    // are the node's: which ones commit is a measurement, and a phone already installed cannot be
    // corrected when a harness changes its mind.
    data class AnswerSubmit(val pane: String, val id: String? = null) : ClientMsg

    data class ConvoLoad(val pane: String, val before: String?) : ClientMsg

    // The finish this device read, named by the `updatedAt` it saw, so a pane that finished again
    // before the frame arrived is not marked read for work nobody has looked at.
    data class DoneRead(val pane: String, val at: String?) : ClientMsg

    // Search the pane's whole scrollback. The node does the searching: this client holds a window
    // on the history and `pane.read recent` caps at 1000 rows with no offset, so a search here was
    // a search of what happened to be in hand. `from` is in rows from the live row, the one
    // coordinate the node's history and this client's ring share.
    data class Find(
        val pane: String,
        val query: String,
        val backward: Boolean = true,
        val from: Int? = null,
    ) : ClientMsg

    // Search the pane's whole transcript, on the machine the harness wrote it on. The same
    // question `find` asks of the scrollback, one model up and answered in turns. Offered only
    // where `caps.convoFind` says a frame is coming back.
    data class ConvoFind(val pane: String, val query: String) : ClientMsg

    // A page of a conversation this pane's agent launched. `id` is opaque and is only ever handed
    // back: it is minted by the node that served the turn and proved against that pane's own
    // session tree, so a client that built one would be asking for a file it cannot name.
    data class ConvoSub(val pane: String, val id: String, val before: String? = null) : ClientMsg

    data class ConvoThink(val pane: String, val sub: String?, val id: String, val open: Boolean) : ClientMsg

    data class ConvoWhole(val pane: String, val sub: String?, val turn: String, val block: Int, val at: Long) : ClientMsg

    data class ConvoSay(val pane: String, val sub: String, val text: String, val id: String) : ClientMsg

    // Steer the running turn, with the words to steer it by. The words are the seam's
    // `Command::Steer` second arm, and a steer with none is the plain nudge.
    data class ConvoSteer(val pane: String, val steer: String, val text: String? = null) : ClientMsg

    // Set a control the source listed, by the id `convo.controls` gave it.
    data class ConvoSet(val pane: String, val control: String, val value: JsonElement) : ClientMsg

    // Run an action the source listed, by the id `convo.actions` gave it, with its arguments.
    data class ConvoAct(val pane: String, val action: String, val args: JsonElement) : ClientMsg

    // Watch a task's output live. `from` is the line to start at; absent is the first.
    data class ConvoFollow(val pane: String, val id: String, val from: Long = 0) : ClientMsg

    // Ask the source for its suggestions of a kind, for a prefix.
    data class ConvoSuggest(val pane: String, val kind: String, val query: String) : ClientMsg

    // Bytes for the agent to work on. The node writes them to a file on the pane's own machine
    // and types the path in, because an agent reached over ssh reads a local path perfectly well
    // and it is the terminal's own image-paste protocol that dies. `name` is a hint at the stem
    // only — the node owns the directory and derives the extension from the bytes. Not `typed`,
    // the node types nothing and answers `pasted` under `id` instead.
    data class Paste(
        val pane: String,
        val b64: String,
        val name: String? = null,
        val typed: Boolean = true,
        val id: String? = null,
    ) : ClientMsg

    // A `Paste` of `size` base64 characters, sent a chunk at a time as the node asks for it.
    data class PasteOpen(
        val rid: Int,
        val pane: String,
        val size: Int,
        val name: String? = null,
        val typed: Boolean = true,
        val id: String? = null,
    ) : ClientMsg

    data class PasteChunk(val rid: Int, val b64: String) : ClientMsg

    data class SetPrefs(val pane: String, val prefs: Map<String, String>) : ClientMsg

    data object Resync : ClientMsg

    data class Approve(val id: String, val decision: Decision) : ClientMsg

    data class Ping(val n: Int) : ClientMsg

    // `rid` is echoed on the ack that answers this op and on nothing else. A surface with one op
    // in flight has no use for it; one that has to know whether *its* ask was the one refused
    // does, because an ack names what the op created and a resize creates nothing.
    data class Manage(val request: ManageOp, val rid: String? = null) : ClientMsg

    // Without this `caps.agent_kinds` and `caps.sessions` are dead on both ends: the node only
    // answers a `caps` it was asked for.
    data object RequestCaps : ClientMsg
}

// `images`: the harness draws a picture pasted into its box as one `[Image #n]` that a single key
// takes whole, and sends the picture with the message (#620).
@Serializable
data class EditKeys(val back: String, val left: String, val right: String, val newline: String, val images: Boolean = false, val paced: Boolean = false)
