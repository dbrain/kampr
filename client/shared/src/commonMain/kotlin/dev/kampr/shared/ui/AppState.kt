package dev.kampr.shared.ui

import androidx.compose.foundation.ScrollState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.model.Area
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.model.AwayBook
import dev.kampr.shared.model.BranchPulls
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.ContainerWatch
import dev.kampr.shared.model.Dismissed
import dev.kampr.shared.model.Fold
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.ForwardTarget
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.Landing
import dev.kampr.shared.model.PullsBook
import dev.kampr.shared.model.ResumeOffers
import dev.kampr.shared.model.RuleDraft
import dev.kampr.shared.model.SearchKind
import dev.kampr.shared.model.SeenDone
import dev.kampr.shared.model.SessionBook
import dev.kampr.shared.model.TriageItem
import dev.kampr.shared.model.anyAdoptionFailing
import dev.kampr.shared.model.closed
import dev.kampr.shared.model.createdPane
import dev.kampr.shared.model.fleetTargets
import dev.kampr.shared.model.newCohortId
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.readDone
import dev.kampr.shared.model.tabOf
import dev.kampr.shared.model.unreadDone
import dev.kampr.shared.model.withoutReadDone
import dev.kampr.shared.net.AnswerApi
import dev.kampr.shared.net.AttachmentApi
import dev.kampr.shared.net.AuthApi
import dev.kampr.shared.net.DeviceRecord
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.Enrolment
import dev.kampr.shared.net.ForwardApi
import dev.kampr.shared.net.Forwarded
import dev.kampr.shared.net.InstallPrompt
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.net.NodeApi
import dev.kampr.shared.net.Pairing
import dev.kampr.shared.net.PasskeyApi
import dev.kampr.shared.net.PasskeyOutcome
import dev.kampr.shared.net.PushApi
import dev.kampr.shared.net.SetupStatus
import dev.kampr.shared.net.anchorPane
import dev.kampr.shared.net.createHttpClient
import dev.kampr.shared.net.createInstallPrompt
import dev.kampr.shared.net.createPasskeys
import dev.kampr.shared.net.defaultEndpoint
import dev.kampr.shared.net.deviceName
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.platform.createPrefs
import dev.kampr.shared.push.KIND_RULE
import dev.kampr.shared.push.Notice
import dev.kampr.shared.push.PushPlatform
import dev.kampr.shared.push.createPushPlatform
import dev.kampr.shared.review.PullPicking
import dev.kampr.shared.review.Reviews
import dev.kampr.shared.review.Viewed
import dev.kampr.shared.theme.CodeFont
import dev.kampr.shared.theme.TerminalFont
import dev.kampr.shared.theme.ThemeId
import dev.kampr.shared.theme.ThemeMode
import dev.kampr.shared.theme.ThemeSpec
import dev.kampr.shared.theme.codeFontOf
import dev.kampr.shared.theme.modeOf
import dev.kampr.shared.theme.terminalFontOf
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.util.isoOfUnix
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.DockerAction
import dev.kampr.shared.wire.FindMatch
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PAST
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.SearchHit
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.SplitDirection
import dev.kampr.shared.wire.Wire
import dev.kampr.shared.wire.talks
import dev.kampr.shared.wire.waiting
import io.ktor.client.HttpClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.launch

enum class PaneView(val key: String) {
    Terminal("terminal"),
    Conversation("conversation"),
    Split("split"),
}

fun viewOf(key: String): PaneView? = PaneView.entries.firstOrNull { it.key == key }

// Two stacks, and every screen is in one of them: the herd holds the list and whatever pane was
// opened out of it, settings holds the address, the pairing code, the machines, the devices,
// appearance and notifications. The desktop sidebar has called that second destination Settings
// since it was written; the phone called it Nodes and the operator could not tell what it was for.
//
// There was a third, "Pane", and it was not a peer of a list of everything: it led to whichever
// pane had last been opened, kept pointing at it after the pane had been left, and fell through to
// the herd when nothing had. A tab has to be a place.
enum class Tab { Herd, Fleet, Settings }

fun screenFor(tab: Tab): Screen = when (tab) {
    Tab.Herd -> Screen.Herd
    Tab.Fleet -> Screen.Fleet
    Tab.Settings -> Screen.Setup
}

fun tabFor(screen: Screen): Tab = when (screen) {
    Screen.Setup, Screen.Devices, Screen.Agents, Screen.Appearance, Screen.Notifications, Screen.Keyboard, Screen.Automations -> Tab.Settings
    is Screen.Automate -> tabFor(screen.from)
    is Screen.RuleEditor -> tabFor(screen.from)
    Screen.Fleet -> Tab.Fleet
    Screen.Herd, Screen.Mosaic, Screen.Away, Screen.Pulls, is Screen.Pane -> Tab.Herd
}

// Two panes of one tab, in the order and the shape the split left them: the source, then the
// pane it made, side by side for a split right and stacked for a split down.
data class MosaicSeed(val panes: List<String>, val stacked: Boolean)

sealed interface Screen {
    data object Herd : Screen
    data object Mosaic : Screen

    // One command across the herd, grouped by the fan-out that produced it. A place of its own
    // rather than a section of the herd: a fleet run is on nobody's desk, and "which host needs
    // me" is not the herd's question.
    data object Fleet : Screen

    // What every agent did since this device was last looked at (docs/35).
    data object Away : Screen

    // The pull requests that concern the person whose herd this is (docs/37).
    data object Pulls : Screen

    // `from` is the screen that opened it, so back from a run opened off Fleet returns to Fleet.
    data class Pane(val paneId: String, val view: PaneView, val from: Screen = Herd) : Screen
    data object Setup : Screen
    data object Devices : Screen

    // The agent devices this node has granted (docs/28): how far each may go unasked, what it has
    // been allowed for good, and what it has done.
    data object Agents : Screen
    data object Appearance : Screen
    data object Notifications : Screen
    data object Keyboard : Screen

    // The rules of docs/38, what waits on somebody, and what they did.
    data object Automations : Screen

    // What this herd does about one thing: `key` is what `auto.about` takes.
    data class Automate(val key: String, val from: Screen) : Screen
    data class RuleEditor(val from: Screen) : Screen
}

// The screen a rule was reached from, past the ones that only lead back to it.
private fun Screen.beneathRules(): Screen = when (this) {
    is Screen.Automate -> from.beneathRules()
    is Screen.RuleEditor -> from.beneathRules()
    else -> this
}

// The herd-management surfaces, which float over whatever screen is showing rather than
// replacing it — everything they act on is behind them.
sealed interface Sheet {
    data class New(val nodeId: String, val paneId: String?) : Sheet
    data class Actions(val paneId: String, val start: ActionStart? = null) : Sheet

    // The list menu, off a row rather than off a screen. `at` is where it hangs from on a desk and
    // null on a phone, which has no pointer and gets the bottom sheet instead.
    data class Menu(val paneId: String, val at: MenuAnchor?) : Sheet

    data class Container(val nodeId: String, val containerId: String) : Sheet
}

// The step of the actions sheet a command opens on.
enum class ActionStart { Rename, Close }

// One field carried both endings and one strip painted both, so a refusal arrived in the colour
// of a success — which on the screen about credentials is the worst version of getting it wrong.
data class Note(val message: String, val refused: Boolean, val code: String)

// Backing out of the system sheet is a decision, not a failure to report.
fun passkeyNoteOf(outcome: PasskeyOutcome): Note? = when (outcome) {
    PasskeyOutcome.Cancelled -> null
    is PasskeyOutcome.Refused -> Note(outcome.reason, refused = true, PASSKEY)
    is PasskeyOutcome.Enrolled -> Note("Passkey enrolled. This device now signs in with it.", refused = false, PASSKEY)
}

private const val KEY_THEME = "theme"
private const val KEY_MODE = "mode"
private const val KEY_TERMINAL_FONT = "terminal.font"
private const val KEY_CODE_FONT = "code.font"
private const val KEY_ENDPOINT = "endpoint"
private const val KEY_TOKEN = "token"
private const val KEY_GATE = "gate"
private const val KEY_DEVICE = "device"
private const val KEY_RECENT = "endpoints"
private const val KEY_AGENT_ARGS = "agent.args."
private const val KEY_RAIL = "sidebar.collapsed"
private const val KEY_CONFIRM = "confirm.risky"
private const val KEY_LAST_PANE = "pane.last"
private const val KEY_AGENT_VIEW = "pane.agent.view"
private const val KEY_FOLDS = "herd.folds"
private const val KEY_PULLS_BESIDE = "pulls.beside"
private const val KEY_DISMISSED = "triage.dismissed"

private const val RECENT_ADDRESSES = 5

// How long a create op's ack stays worth acting on. Generous on purpose: it is the window in which
// an *unrelated* patch may land in front of the one carrying the pane, and the cost of overrunning
// it is that the operator lands on the herd, which is where they were.
private const val CREATE_OPEN_WINDOW_MS = 15_000.0
private const val MCP_INSTALL = "mcp-install:"
private const val PASSKEY = "passkey"
private const val FORWARD = "forward"

// A node from before 0.1.119 keeps no sessions and does not say `native`, so its + makes the
// workspace it always did: a herd is upgraded a host at a time.
fun quickSessionOp(node: NodeInfo): ManageOp = when (node.native) {
    true -> ManageOp.NativeCreate(node.id)
    else -> ManageOp.WorkspaceCreate(node.id)
}

class AppState(
    private val scope: CoroutineScope,
    val store: KamprStore = KamprStore(),
    val prefs: Prefs = createPrefs(),
    private val derived: Endpoint? = defaultEndpoint(),
    // The service worker outlives every page and cannot read where the token is kept, so it is
    // handed over on the way past. Without it a push arrives, warms nothing, and the tap that
    // follows loads from cold.
    val push: PushPlatform = createPushPlatform(),
) {
    // One for the app's life, closed with it: a client per call paid for an engine and a connection
    // pool on every connect, every attachment and every settings fetch.
    internal val http: HttpClient = createHttpClient()

    val connection = KamprConnection(scope, store)

    // ADR 0013's leases, owned by this session rather than by the views that come and go asking for
    // them — see `MatchHolds`. The node's own ceiling on one is this socket; this is the same
    // ownership on this side of it.
    private val matches = MatchHolds(scope) { connection.send(it) }

    suspend fun claimMatch(paneId: String, cols: Int, rows: Int, grow: Boolean = false) = matches.claim(paneId, cols, rows, grow)

    fun releaseMatch(paneId: String, linger: Boolean) = matches.release(paneId, linger)

    val holdsLost: SharedFlow<String> get() = matches.lost

    var theme: ThemeSpec by mutableStateOf(themeOf(prefs.get(KEY_THEME)))
        private set

    var themeMode: ThemeMode by mutableStateOf(modeOf(prefs.get(KEY_MODE)))
        private set

    var terminalFont: TerminalFont by mutableStateOf(terminalFontOf(prefs.get(KEY_TERMINAL_FONT)))
        private set

    var codeFont: CodeFont by mutableStateOf(codeFontOf(prefs.get(KEY_CODE_FONT)))
        private set

    // A device with nothing to connect *with* opens on the screen that asks for it, rather than on
    // a herd it cannot fetch behind an error about a connection nobody asked it to make. An address
    // is not enough: the browser is served by the node, so it can always derive one, and a page that
    // has never paired would otherwise land on a herd that stays empty forever.
    var screen: Screen by mutableStateOf(if (endpoint?.token == null) Screen.Setup else Screen.Herd)
        private set

    // The herd list's scroll, owned here rather than by the list that comes and goes with the
    // screen: opening a pane swaps the branch out and a `rememberScrollState` would reset to the
    // top on the way back, which is the report. The state outlives the pane because this object
    // does, and the list reads it on the way in.
    val herdScroll = ScrollState(0)

    var sheet: Sheet? by mutableStateOf(null)
        private set

    val containers = ContainerWatch(
        scope,
        send = { connection.manage(it) },
        post = { connection.send(it) },
        pushes = { store.hello.value?.caps?.dockerWatch == true },
    ) {
        opening(it)
        closeSheet()
    }

    val resumes = ResumeOffers({ connection.send(it) }, { opening(it) }, { store.noteRefusal(it) })

    val filtering = Filtering(prefs, store, scope) { connection.send(it) }

    val away = AwayBook(prefs, { store.herd.value }) { connection.send(it) }

    private var beforeAway: Screen = Screen.Herd

    fun openAway(now: Double) {
        away.open(now)
        when (val here = screen.beneathRules()) {
            Screen.Away -> Unit

            Screen.Pulls -> beforeAway = beforePulls

            // Opened from the page, so closing the page must not lead back into it.
            is Screen.Pane if here.from == Screen.Away -> beforeAway = here.copy(from = Screen.Herd)

            else -> beforeAway = here
        }
        go(Screen.Away)
    }

    fun closeAway() = go(beforeAway)

    val listsPulls: Boolean get() = store.hello.value?.caps?.let { it.manage && it.prsList } == true

    val pulls = PullsBook(prefs, { store.hello.value?.nodeId?.takeIf { listsPulls } }, { !store.readOnly }) { connection.send(it) }

    val pushesPulls: Boolean get() = listsPulls && store.hello.value?.caps?.prsWatch == true

    // Whether they stand beside Sessions and Machines, where a machine has a login to read them with.
    var pullsBeside: Boolean by mutableStateOf(prefs.get(KEY_PULLS_BESIDE) != "off")
        private set

    val pullsListed: Boolean get() = pullsBeside && store.hello.value?.caps?.prsWatch != false && pulls.pulls?.accounts?.isNotEmpty() == true

    private var pullsPage = false

    fun putPullsBeside(on: Boolean) {
        pullsBeside = on
        prefs.set(KEY_PULLS_BESIDE, if (on) null else "off")
        watchPulls()
    }

    fun pullsPage(shown: Boolean) {
        pullsPage = shown
        watchPulls()
    }

    private fun watchPulls() = pulls.watch(store.status.value is ConnectionStatus.Live && pushesPulls && store.looking.value.shown && (pullsBeside || pullsPage))

    private val readsPull: Boolean get() = store.hello.value?.caps?.let { it.manage && it.prsOne } == true

    val branchPulls = BranchPulls({ store.hello.value?.nodeId?.takeIf { readsPull } }) { connection.send(it) }

    private var beforePulls: Screen = Screen.Herd

    // Neither page is ever where the other closes to, or the two would lead to each other for good.
    fun openPulls() {
        when (val here = screen.beneathRules()) {
            Screen.Pulls -> Unit
            Screen.Away -> beforePulls = beforeAway
            is Screen.Pane if here.from == Screen.Pulls -> beforePulls = here.copy(from = Screen.Herd)
            else -> beforePulls = here
        }
        go(Screen.Pulls)
    }

    fun closePulls() = go(beforePulls)

    val listsAutos: Boolean get() = store.hello.value?.caps?.let { it.manage && it.autos } == true

    // Every op but the reads is a full device's alone.
    val automates: Boolean get() = listsAutos && store.decides

    val autos = AutosBook({ store.hello.value?.nodeId?.takeIf { listsAutos } }, { store.decides }) { connection.send(it) }

    var drafting: RuleDraft? by mutableStateOf(null)
        private set

    fun automate(key: String) {
        autos.forgetNews()
        go(Screen.Automate(key, screen.beneathRules()))
    }

    fun editRule(draft: RuleDraft) {
        autos.forgetNews()
        autos.forgetTry()
        drafting = draft
        go(Screen.RuleEditor(screen))
    }

    fun draft(next: RuleDraft) {
        drafting = next
    }

    private fun askResumes(herd: Herd) {
        if (store.status.value is ConnectionStatus.Live && store.canManage) resumes.herd(herd.nodes)
    }

    private fun show(which: Sheet?) {
        sheet = which
        if (which is Sheet.Container) containers.watch(which.nodeId, which.containerId) else containers.stop()
    }

    var folds: Folds by mutableStateOf(Folds.decode(prefs.get(KEY_FOLDS)))
        private set

    fun fold(node: String, fold: Fold, open: Boolean) {
        folds = folds.with(node, fold, open)
        prefs.set(KEY_FOLDS, folds.encode())
    }

    fun showArea(node: String, area: Area) {
        folds = folds.showing(node, area)
        prefs.set(KEY_FOLDS, folds.encode())
    }

    var dismissed: Dismissed by mutableStateOf(Dismissed.decode(prefs.get(KEY_DISMISSED)))
        private set

    fun triage(): List<TriageItem> = store.triage().filterNot(dismissed::hides)

    fun dismiss(item: TriageItem) = keepDismissed(dismissed.with(item))

    private fun keepDismissed(next: Dismissed) {
        if (next == dismissed) return
        dismissed = next
        prefs.set(KEY_DISMISSED, next.encode().ifEmpty { null })
    }

    // Survives a reload because the browser is where this client is most often left open: an
    // operator who collapsed the sidebar to read a pane has not asked for it back on every refresh.
    var sidebarCollapsed: Boolean by mutableStateOf(prefs.get(KEY_RAIL) == "1")
        private set

    val reading = ReadingWidth(prefs)

    val diffs = DiffLayout(prefs)
    val copies = RemoteCopies(prefs)

    val reviews = Reviews(prefs)

    val pullPicks = PullPicking(prefs)

    val viewed = Viewed(prefs)

    var confirmRisky: Boolean by mutableStateOf(prefs.get(KEY_CONFIRM) == "1")
        private set

    fun confirmRisky(on: Boolean) {
        confirmRisky = on
        prefs.set(KEY_CONFIRM, if (on) "1" else null)
    }

    fun collapseSidebar(collapsed: Boolean) {
        sidebarCollapsed = collapsed
        prefs.set(KEY_RAIL, if (collapsed) "1" else null)
    }

    // The one thing that lets this device recognise itself in a list of devices, so it does not
    // offer to revoke the connection it is speaking over.
    var deviceId: String? by mutableStateOf(prefs.get(KEY_DEVICE))
        private set

    var pairingError: String? by mutableStateOf(null)
        private set

    // A passkey needs both halves to be true: an origin that can carry an RP ID, which
    // `hello.security.passkeys` answers, and an authenticator API, which only the platform can.
    private val passkeys = createPasskeys()

    private val install: InstallPrompt = createInstallPrompt()

    var installable: Boolean by mutableStateOf(false)
        private set

    val passkeysUsable: Boolean get() = passkeys.available

    var note: Note? by mutableStateOf(null)
        private set

    // Everything time-shaped here compares the node's clock against this device's: a pane's age is
    // stamped there and rendered here, and a snooze is computed here and filtered there.
    var clockOffsetMs: Double by mutableStateOf(0.0)
        private set

    // What the node says about itself and the devices it has paired, for the settings screens.
    var setup: SetupStatus? by mutableStateOf(null)
        private set

    var devices: List<DeviceRecord> by mutableStateOf(emptyList())
        private set

    private var described: Pair<Endpoint, ServerMsg.Hello?>? = null
    private var describing: Job? = null

    // Once per address, token and greeting. A socket that drops and comes back to the same node is
    // greeted with an equal `hello` and asks again for nothing; a node back on another build, a
    // device paired or signed out, or a device revoked or renewed from here (`again`) does.
    // Not gated on a live socket: `/api/node` needs no token, and a device that has none yet is
    // exactly the one that has to be told this node takes a passkey.
    fun describeNode(again: Boolean = false) {
        val target = endpoint
        val asked = target?.let { it to store.hello.value }
        if (!again && asked == described) return
        described = asked
        describing?.cancel()
        if (target == null) {
            setup = null
            devices = emptyList()
            return
        }
        describing = scope.launch {
            val api = AuthApi(http, target)
            setup = api.status()
            devices = if (target.token != null) api.devices() else emptyList()
        }
    }

    fun close() = http.close()

    val endpoint: Endpoint?
        get() {
            val saved = prefs.get(KEY_ENDPOINT) ?: return derived
            return Endpoint(saved, prefs.get(KEY_TOKEN), prefs.get(KEY_GATE))
        }

    // Per device rather than per node: it is a habit of whoever is holding the phone, and the
    // node's own `prefs` frame is keyed by pane, so it cannot hold a per-harness setting.
    val agentArgs: AgentArgs = PrefsAgentArgs(prefs)

    val recentAddresses: List<String>
        get() = prefs.get(KEY_RECENT).orEmpty().split('\n').filter { it.isNotBlank() }

    fun rememberAddress(url: String) {
        val kept = (listOf(url) + recentAddresses.filter { it != url }).take(RECENT_ADDRESSES)
        prefs.set(KEY_RECENT, kept.joinToString("\n"))
    }

    fun start() {
        watchInstallability()
        scope.launch { store.hello.collect { describeNode() } }
        val target = endpoint ?: return
        // `useEndpoint` has refused to dial a tokenless address since 0.1.1 — "having nothing to
        // keep is not a reason to dial anyway and retry in silence". This is the other entry point,
        // and on the web it is the one that runs on every load.
        if (target.token == null) return
        push.prepare(target.token)
        announcePush(target)
        connection.connect(target)
        warm(target)
    }

    val notices: SocketNotices? = push.shade?.let { shade ->
        SocketNotices(
            scope,
            prefs,
            shade,
            api = { endpoint?.takeIf { it.token != null }?.let { AnswerApi(http, it) } },
            watching = { if (shade.inFront) onScreen().toSet() else emptySet() },
            send = connection::send,
            open = ::openNotice,
        )
    }

    // Opens an address in the browser, which only the window can.
    var browse: (String) -> Unit = {}

    private fun openNotice(notice: Notice) {
        val url = notice.url?.let(::httpsUrl)
        when {
            notice.kind == "approval" -> go(Screen.Agents)
            notice.pane != null -> openPane(notice.pane, PaneView.Conversation.takeIf { notice.kind != KIND_RULE })
            url != null -> browse(url)
            else -> visit(screenNamed(notice.screen) ?: Screen.Herd, wallClockMillis() + clockOffsetMs)
        }
    }

    fun install() {
        scope.launch {
            install.prompt()
            installable = install.available
        }
    }

    // `beforeinstallprompt` fires once, on the browser's own schedule, and often after wasm has
    // booted. Polling briefly is what turns "the event already went past" into an affordance.
    private fun watchInstallability() {
        scope.launch {
            repeat(30) {
                installable = install.available
                if (installable) return@launch
                delay(1_000)
            }
        }
    }

    // The unlock link is read once, so an address typed or picked again without it still goes
    // through the gate this device was given for that node.
    private fun withHeldGate(target: Endpoint): Endpoint = when {
        target.gate != null -> target
        prefs.get(KEY_ENDPOINT) == target.baseUrl -> target.copy(gate = prefs.get(KEY_GATE))
        else -> target
    }

    fun useEndpoint(aimed: Endpoint) {
        val target = withHeldGate(aimed)
        scope.launch {
            pairingError = null
            val code = target.token?.trim()?.takeIf { it.isNotEmpty() }
            if (code == null) {
                // A blank code means "point at this address with what I already have". Treating it
                // as a token threw the enrolment away every time the address alone was edited —
                // and having nothing to keep is not a reason to dial anyway and retry in silence.
                val held = prefs.get(KEY_TOKEN)
                if (held == null) {
                    pairingError = "This device is not paired with that node yet. Type the pairing " +
                        "code it printed, or sign in with a passkey."
                    return@launch
                }
                adopt(target.copy(token = held), deviceId)
                return@launch
            }
            val enrolment = exchange(target, code) ?: return@launch
            adopt(target.copy(token = enrolment.token), enrolment.deviceId)
        }
    }

    // Local first: a node that cannot be reached is no reason to stay signed in here, and the
    // token it still holds dies with its TTL.
    fun signOut() {
        val target = endpoint ?: return
        connection.disconnect()
        deviceId = null
        prefs.set(KEY_DEVICE, null)
        prefs.set(KEY_TOKEN, null)
        push.prepare(null)
        describeNode()
        if (target.token == null) return
        scope.launch { AuthApi(http, target).logout() }
    }

    fun dismissPairingError() {
        pairingError = null
    }

    fun dismissNote() {
        note = null
    }

    // Enrolling from an already-paired device: the node mints a second device around the new
    // credential, so what comes back is a token this client keeps using.
    fun enrolPasskey() {
        scope.launch {
            val target = endpoint ?: return@launch
            val outcome = withPasskeys(target) { it.enrol(deviceName()) }
            if (outcome is PasskeyOutcome.Enrolled) {
                adopt(target.copy(token = outcome.enrolment.token), outcome.enrolment.deviceId)
            }
            note = passkeyNoteOf(outcome)
        }
    }

    // Signing in with one instead of typing a pairing code, which is the only enrolment path that
    // does not need somebody at the console.
    fun signInWithPasskey(aimed: Endpoint) {
        val target = withHeldGate(aimed)
        scope.launch {
            pairingError = null
            when (val outcome = withPasskeys(target.copy(token = null)) { it.signIn() }) {
                PasskeyOutcome.Cancelled -> {}

                is PasskeyOutcome.Refused -> pairingError = outcome.reason

                is PasskeyOutcome.Enrolled ->
                    adopt(target.copy(token = outcome.enrolment.token), outcome.enrolment.deviceId)
            }
        }
    }

    private suspend fun <T> withPasskeys(target: Endpoint, block: suspend (PasskeyApi) -> T): T = block(PasskeyApi(http, target, passkeys))

    private fun adopt(resolved: Endpoint, device: String?) {
        deviceId = device
        prefs.set(KEY_DEVICE, device)
        prefs.set(KEY_ENDPOINT, resolved.baseUrl)
        prefs.set(KEY_TOKEN, resolved.token)
        prefs.set(KEY_GATE, resolved.gate)
        rememberAddress(resolved.baseUrl)
        push.prepare(resolved.token)
        announcePush(resolved)
        connection.connect(resolved)
        warm(resolved)
        describeNode()
    }

    // A refused code is a refusal. Handing the typed code to the socket as a bearer is what turned
    // one mistyped character into an endless `auth.rejected` loop with nothing at all on screen.
    private suspend fun exchange(target: Endpoint, code: String): Enrolment? {
        val outcome = AuthApi(http, target).pair(code, deviceName())
        pairingError = when (outcome) {
            is Pairing.Enrolled -> null

            Pairing.Refused ->
                "That pairing code was not accepted. Codes expire after ten minutes, " +
                    "and one printed at a console needs a keypress there before it works."

            Pairing.Busy -> "That node is busy. The code is still good — try again in a moment."

            Pairing.Unreachable -> "Could not reach that node. The code is still good."
        }
        return (outcome as? Pairing.Enrolled)?.enrolment
    }

    suspend fun <T> attachments(unconnected: T, call: suspend AttachmentApi.() -> T): T {
        val target = endpoint ?: return unconnected
        return AttachmentApi(http, target).call()
    }

    fun forward(to: ForwardTarget, open: (String) -> Unit, refused: () -> Unit = {}) {
        val target = endpoint ?: return refused()
        scope.launch {
            val outcome = ForwardApi(http, target).open(to)
            when (outcome) {
                is Forwarded.Opened -> open(outcome.url)

                is Forwarded.Refused -> {
                    refused()
                    note = Note(outcome.reason, refused = true, FORWARD)
                }
            }
        }
    }

    // The service worker's warm cache is written behind every push and was read by nobody: the
    // page never asked for either URL it holds. Asking is what turns a tap on a notification into
    // a herd that is already painted when the socket finishes opening.
    // Re-states a subscription this device already holds, so the node's record of what this
    // client can read is this build's and not the one it first subscribed under. Idempotent — the
    // node upserts on the endpoint — and silent: a device with no subscription has nothing to say
    // and says nothing.
    //
    // Without it a phone that subscribed under an older build goes on receiving only the kinds
    // that build declared, with nothing anywhere saying why the rest never arrive.
    private fun announcePush(target: Endpoint) {
        if (target.token == null) return
        scope.launch {
            val enrolment = push.enrolment() ?: return@launch
            PushApi(http, target).subscribe(enrolment)
        }
    }

    private fun warm(target: Endpoint) {
        if (target.token == null) return
        scope.launch {
            val api = NodeApi(http, target)
            api.clockOffsetMillis()?.let { clockOffsetMs = it }
            val body = api.warm()
            // Only ahead of the socket, never over it: the live herd is the truth the moment it
            // arrives, and a cached copy landing late would be a herd going backwards.
            if (body != null && !store.herd.value.known) {
                Wire.decode(body)?.let(store::accept)
            }
        }
    }

    fun selectTheme(id: ThemeId) {
        theme = themeOf(id.key)
        prefs.set(KEY_THEME, id.key)
    }

    fun selectMode(mode: ThemeMode) {
        themeMode = mode
        prefs.set(KEY_MODE, mode.key)
    }

    fun selectTerminalFont(font: TerminalFont) {
        terminalFont = font
        prefs.set(KEY_TERMINAL_FONT, font.key)
    }

    fun selectCodeFont(font: CodeFont) {
        codeFont = font
        prefs.set(KEY_CODE_FONT, font.key)
    }

    fun openSheet(which: Sheet) {
        if (!store.canManage && which !is Sheet.Actions) return
        // A stale ack from an earlier op would otherwise close the sheet the moment it opened.
        store.clearManaged()
        show(which)
    }

    fun openContainer(nodeId: String, containerId: String) = openSheet(Sheet.Container(nodeId, containerId))

    fun closeSheet() {
        show(null)
    }

    val map = PaneMap(connection)

    fun openMap() {
        (screen as? Screen.Pane)?.let { map.show(store.herd.value.tabOf(it.paneId)) }
    }

    var files: List<FilesPlace> by mutableStateOf(emptyList())
        private set

    fun open(place: FilesPlace) {
        if (files.lastOrNull() != place) files = files + place
    }

    fun replaceFile(place: FilesPlace) {
        files = files.dropLast(1) + place
    }

    fun backFiles() {
        files = files.dropLast(1)
    }

    fun closeFiles() {
        files = emptyList()
    }

    fun manage(op: ManageOp) {
        connection.manage(op)
    }

    fun approvalsWaiting(nowMillis: Double): List<Approval> = if (store.decides) store.approvals.value.waiting(nowMillis) else emptyList()

    fun decide(id: String, decision: Decision) {
        if (store.decides) connection.send(ClientMsg.Approve(id, decision))
    }

    // A notification's answer, held until there is a socket to say it on and a role to say it with.
    private var linkedAnswer: Pair<String, Decision>? = null

    fun followApproval(id: String, decision: Decision?) {
        if (decision == null) return go(Screen.Agents)
        linkedAnswer = id to decision
        answerLinked()
    }

    private fun answerLinked() {
        val (id, decision) = linkedAnswer ?: return
        if (store.status.value !is ConnectionStatus.Live) return
        linkedAnswer = null
        decide(id, decision)
    }

    // Off the loop on the node and seconds long, so the answer is caught by its rid rather than by
    // whatever is in front of the operator when it lands.
    fun installMcp(nodeId: String) {
        if (!store.canManage || !store.decides) return
        connection.send(ClientMsg.Manage(ManageOp.McpInstall(nodeId), MCP_INSTALL + nodeId))
    }

    private fun mcpInstalled(ack: ServerMsg.Managed) {
        if (ack.op != ManageOp.McpInstall.OP || ack.rid?.startsWith(MCP_INSTALL) != true) return
        note = when {
            !ack.ok -> Note(ack.message ?: "Kampr MCP was not installed.", refused = true, ack.op)
            ack.installed == false -> Note("Already installed", refused = false, ack.op)
            else -> Note("Installed", refused = false, ack.op)
        }
    }

    // The + beside a machine. There is no sheet in front of this one, so the two things a sheet
    // does for a create — open what it made, and say when the node refused — are both here.
    //
    // Nothing is filled in on purpose: a session with no command and no directory is the login
    // shell in the operator's home. Everything that has a decision in it, the desk included, is
    // still behind the bar's +.
    fun quickSession(nodeId: String) {
        if (!store.canManage) return
        val node = store.herd.value.nodes.firstOrNull { it.id == nodeId } ?: NodeInfo(nodeId)
        ask(QuickSession(quickSessionOp(node), wallClockMillis() + CREATE_OPEN_WINDOW_MS))
    }

    fun containerShell(nodeId: String, containerId: String) {
        if (!store.canManage) return
        ask(QuickSession(ManageOp.Docker(DockerAction.Shell, nodeId, containerId), wallClockMillis() + CREATE_OPEN_WINDOW_MS))
    }

    // Both halves open together only where a mosaic can show them.
    fun splitPane(paneId: String, direction: SplitDirection, mosaic: Boolean) {
        if (!store.canManage) return
        ask(QuickSession(ManageOp.PaneSplit(paneId, direction), wallClockMillis() + CREATE_OPEN_WINDOW_MS, (paneId to direction).takeIf { mosaic }))
    }

    fun clearPane(paneId: String) {
        if (!store.canManage) return
        ask(QuickSession(ManageOp.PaneClear(paneId), wallClockMillis() + CREATE_OPEN_WINDOW_MS))
    }

    private fun ask(press: QuickSession) {
        val pending = quickSession
        if (pending != null && wallClockMillis() <= pending.by) {
            return store.noteRefusal(ServerMsg.Managed(press.op.op, ok = false, id = null, message = "Still waiting for the node to answer the last one."))
        }
        // A stale ack from an earlier op would otherwise be read as this one's.
        store.clearManaged()
        quickSession = press
        manage(press.op)
    }

    // Bounded for the same reason `creating` is: nothing settles a structural op before its ack,
    // and an intent nobody cancelled would one day act on somebody else's.
    private data class QuickSession(val op: ManageOp, val by: Double, val split: Pair<String, SplitDirection>? = null)

    private var quickSession: QuickSession? = null

    private fun quickSessionAcked(ack: ServerMsg.Managed) {
        val press = quickSession ?: return
        if (ack.op != press.op.op) return
        quickSession = null
        if (wallClockMillis() > press.by) return
        // A press that silently does nothing is the worst of the three endings, and the node's
        // refusal is the only thing that knows why — a keeper that would not start, a machine that
        // has gone since the herd was drawn.
        val made = ack.id
        val split = press.split
        when {
            !ack.ok -> store.noteRefusal(ack)
            made != null && split != null -> openingSplit(split.first, made, split.second)
            else -> opening(made)
        }
    }

    // Whether the find bar is up, and for which pane. Held here rather than in the bar so that
    // leaving the pane closes it: a query bar over a pane it was not opened on would send the next
    // search to the wrong history.
    var findingOn: String? by mutableStateOf(null)
        private set

    // What the find bar opens with, when it was opened to look for something already chosen.
    var findQuery: String by mutableStateOf("")
        private set

    fun openFind(paneId: String, query: String = "") {
        findingOn = paneId
        findQuery = query
        find(paneId, query)
    }

    fun showFound(paneId: String, hit: FindMatch) {
        store.pane(paneId).findAt = hit
        closeFind()
    }

    fun closeFind() {
        findingOn = null
        findQuery = ""
        store.clearFound()
    }

    fun openHit(row: SearchRow, query: String) = when (row.kind) {
        SearchKind.Convos -> openSaid(row.node, row.hit, query)
        SearchKind.Files -> row.hit.path?.let { open(FilesPlace.File(row.node, anchorPane(row.node), it, line = row.hit.row)) } ?: Unit
        SearchKind.Output -> openPrinted(row.hit, query)
    }

    // A line a session printed: the session, with the find bar already on it. One that ended is not
    // in the herd, so its record is asked for by id to name it.
    private fun openPrinted(hit: SearchHit, query: String) {
        if (hit.ended && store.paneInfo(hit.pane) == null) filtering.history.fetch(hit.pane)
        openPane(hit.pane, PaneView.Terminal)
        openFind(hit.pane, query)
    }

    // A turn somebody said: its conversation, with the transcript's own search standing on it. One no
    // pane is on is in no herd and no archive, so what the hit says of it is what names it.
    private fun openSaid(node: String, hit: SearchHit, query: String) {
        if (hit.ended) {
            store.archive(
                listOf(
                    PaneInfo(
                        id = hit.pane,
                        nodeId = node,
                        title = hit.title,
                        cwd = hit.cwd,
                        agent = hit.agent,
                        hasConversation = true,
                        converses = true,
                        provider = PAST,
                        updatedAt = hit.at?.let(::isoOfUnix),
                    ),
                ),
            )
        }
        store.pane(hit.pane).landing = hit.turn?.let { Landing(it, query, hit.line, hit.role.orEmpty()) }
        openPane(hit.pane, PaneView.Conversation)
    }

    // The node searches, not this client: the ring here is a window on the pane's history and
    // `pane.read recent` caps at 1000 rows with no offset, so a search made locally would be a
    // search of whatever happened to be in hand.
    fun find(paneId: String, query: String, backward: Boolean = true, from: Int? = null) {
        if (query.isBlank()) return
        connection.send(ClientMsg.Find(paneId, query, backward, from))
    }

    // An answer to a fleet host, typed as the ordinary pane input every other reply uses. There is
    // no `fleet.answer` and there should not be: a second way to type into a terminal is a second
    // thing to get wrong.
    fun answerFleet(paneId: String, text: String) {
        connection.send(ClientMsg.InputText(paneId, text + "\n"))
    }

    // One command, one op per machine that can be reached, all sharing a cohort so the board can
    // gather them. The cohort is minted here because a run spans hosts and no single node can name
    // one.
    fun runFleet(command: String) {
        val line = command.trim()
        if (line.isEmpty()) return
        val targets = fleetTargets(store.herd.value.orderedNodes())
        if (targets.isEmpty()) return
        val cohort = newCohortId(wallClockMillis().toLong())
        targets.forEach { node ->
            connection.manage(ManageOp.FleetRun(node = node.id, cohort = cohort, command = line))
        }
        go(Screen.Fleet)
    }

    private var visited: String? = null

    // The pane that was open before this one.
    var lastPane: String? = null
        private set

    // Watch on arrival, unwatch on departure: an observer that outlives the screen holding it is
    // exactly the thing the mosaic's observer count would then be lying about.
    fun go(target: Screen) {
        show(null)
        files = emptyList()
        val leaving = (screen as? Screen.Pane)?.paneId
        if (target is Screen.Pane) connection.watch(target.paneId)
        map.close()
        if (leaving != null && leaving != (target as? Screen.Pane)?.paneId) connection.unwatch(leaving)
        if (target is Screen.Pane && target.paneId != visited) {
            lastPane = visited
            visited = target.paneId
        }
        screen = target
        if (target != Screen.Mosaic) mosaicFocus = null
        looksAt(paneInHand)
        leaveClosedPane(store.herd.value)
    }

    private var lookingAt: String? = null

    // Every way onto a session and off one passes here, so each is a visit (docs/36 §3).
    private fun looksAt(pane: String?) {
        val was = lookingAt
        if (was == pane) return
        lookingAt = pane
        if (was != null) {
            sessions.left(was)
            tellVisit(was)
        }
        if (pane != null) {
            sessions.opened(pane)
            tellVisit(pane)
        }
    }

    private fun tellVisit(pane: String) {
        val caps = store.hello.value?.caps
        if (store.status.value !is ConnectionStatus.Live || caps?.herdVisits != true || store.readOnly) return
        connection.send(ClientMsg.Manage(ManageOp.HerdVisit(pane)))
    }

    private fun looked(shown: Boolean) {
        if (shown) return sessions.cameBack()
        val pane = lookingAt ?: return
        sessions.away(pane)
        tellVisit(pane)
    }

    // True while the pane on screen is showing a default nobody asked for. `prefs` is the third
    // frame of the greeting and lands after `herd`, so anything that opens a pane the moment the
    // herd arrives reads a memory that is not there yet — and without this the guess would stand
    // for the rest of the session, which is the whole of "it forgot what I picked".
    private var awaitingRemembered = false

    // What this device last chose for this pane, and the terminal when it has chosen nothing. The
    // old default read the pane instead — an agent with no ring opened in Conversation — and a
    // ring of zero says only that there is no history above the grid, not that there is no grid:
    // the observe stream paints one either way, and every live Claude pane reports zero because
    // the harness clears the scrollback when it takes the screen (#30, #231). So that branch was
    // spending the operator's own choice on a guess about a pane with something to show regardless.
    // Whether this client is drawing at phone size. Set by the composable that knows the window,
    // and what moves the default view until this device has chosen one for an agent: a 213-column
    // grid on a 411 dp screen is not a terminal anybody can use, and a conversation is. On a desktop — and in the CLI, which made
    // the same change for the same reason — the terminal is what a terminal client opens on.
    var compact: Boolean = false

    // Opening the pane is what marks its `done` read. herdr's own marker is left alone, since
    // clearing it would take a focus op, which is the operator's press; the node is told instead,
    // and it is what takes the finish off every other device.
    val seenDone = SeenDone(prefs)

    val sessions = SessionBook(prefs, { store.herd.value.withoutReadDone(seenDone) }) { ((wallClockMillis() + clockOffsetMs) / 1000).toLong() }

    fun openPane(paneId: String, prefer: PaneView? = null) {
        prefs.set(KEY_LAST_PANE, paneId)
        land(paneId, prefer)
    }

    // Opening a pane the operator did not pick this time: the one they were last on, or a default.
    // Not remembered, so a pane missing from the first herd (a peer still joining) is tried again
    // on the next launch rather than overwritten by whatever stood in for it.
    fun land(paneId: String, prefer: PaneView? = null) {
        seenDone.saw(store.paneInfo(paneId))
        // Opening the pane *is* the read, so the notification standing for it comes down now
        // rather than at the next herd update — which is up to a poll interval away, and is a
        // notification for something the operator is looking at.
        reconcileNotifications(store.herd.value)
        if (!store.paneInfo(paneId).paints) {
            awaitingRemembered = false
            go(Screen.Pane(paneId, PaneView.Conversation, origin()))
            return
        }
        val remembered = store.prefsFor(paneId).view?.let(::viewOf)
        talking = paneId to store.paneInfo(paneId).talks
        awaitingRemembered = prefer == null && remembered == null
        go(Screen.Pane(paneId, prefer ?: remembered ?: defaultViewOf(paneId), origin()))
    }

    private fun origin(): Screen = when (val here = screen) {
        is Screen.Pane -> here.from
        Screen.Fleet, Screen.Mosaic, Screen.Away, Screen.Pulls, Screen.Automations -> here
        else -> Screen.Herd
    }

    // The operator's own choice always wins; this is only what a pane nobody has chosen for opens
    // on. `converses` rather than `hasConversation`: a session that opened a minute ago has an
    // adapter and no transcript file, and it is exactly the one somebody is about to talk to.
    private fun defaultViewOf(paneId: String): PaneView {
        val pane = store.herd.value.panes.firstOrNull { it.id == paneId } ?: return PaneView.Terminal
        return if (pane.talks) agentView() else PaneView.Terminal
    }

    // The last view this device chose on any agent, so a pane nobody has chosen for opens the way
    // the operator usually reads one.
    private fun agentView(): PaneView = prefs.get(KEY_AGENT_VIEW)?.let(::viewOf) ?: if (compact) PaneView.Conversation else PaneView.Terminal

    private var talking: Pair<String, Boolean>? = null

    // A shell offers no switch, so the view it opened on was never a choice, and an agent launched
    // in it would otherwise be read through the shell's terminal for as long as it runs.
    private fun followLaunchedAgent(herd: Herd) {
        val current = screen as? Screen.Pane ?: return
        val talks = herd.panes.firstOrNull { it.id == current.paneId }?.talks ?: return
        val was = talking?.takeIf { it.first == current.paneId }?.second
        talking = current.paneId to talks
        if (was == false && talks) screen = current.copy(view = agentView())
    }

    private fun adoptRememberedView() {
        if (!awaitingRemembered) return
        val current = screen as? Screen.Pane ?: return
        val view = store.prefsFor(current.paneId).view?.let(::viewOf) ?: return
        awaitingRemembered = false
        // Not `go`: the pane is the one already being watched, and re-entering it would churn the
        // watch. Not `setPaneView` either — this is the node's own memory arriving, not a write.
        screen = current.copy(view = view)
    }

    private var reattached = false

    // Once per launch, on the first herd that is known: a rotation or a resize re-runs the
    // scaffold's launch effect, and an operator who went back to the list did not ask to be sent
    // back into the pane. Reattaching is a watch like any other open, never a focus (ADR 0015).
    private fun reattach(herd: Herd) {
        if (reattached || !herd.known) return
        reattached = true
        if (screen != Screen.Herd) return
        val last = prefs.get(KEY_LAST_PANE) ?: return
        if (herd.panes.any { it.id == last }) land(last)
    }

    private var seenOnScreen: PaneInfo? = null

    // A desk keeps the herd beside the pane, so there the pane and its last output stay on screen.
    private fun leaveClosedPane(herd: Herd) {
        val paneId = (screen as? Screen.Pane)?.paneId ?: return
        herd.panes.firstOrNull { it.id == paneId }?.let {
            seenOnScreen = it
            return
        }
        val seen = seenOnScreen?.takeIf { it.id == paneId }
        if (compact && herd.closed(paneId, seen != null, seen)) back()
    }

    fun setPaneView(view: PaneView) {
        val current = screen
        if (current !is Screen.Pane) return
        awaitingRemembered = false
        screen = current.copy(view = view)
        if (store.paneInfo(current.paneId).talks) prefs.set(KEY_AGENT_VIEW, view.key)
        connection.send(ClientMsg.SetPrefs(current.paneId, mapOf("view" to view.key)))
    }

    fun selectTab(tab: Tab) = go(screenFor(tab))

    fun back() {
        go((screen as? Screen.Pane)?.from ?: Screen.Herd)
    }

    // A notification the node sent is a summary of the moment it sent it. This client sees the
    // herd move first-hand, so a prompt answered anywhere else comes down here without waiting for
    // a push to say so — which is the case the node cannot help with at all when the phone was
    // asleep and the answer happened at the desk.
    //
    // `known` is the guard that matters: an unloaded herd has no blocked panes either, and
    // reconciling against it would take down the very notification whose tap opened the app.
    //
    // The finished half is reconciled against what this device has *read* rather than against
    // herdr's own marker: only focusing the pane at the desk clears that (#357, #396), and
    // opening it here deliberately does not (rule 3). So a finish read in this app comes off this
    // phone without anything being written back to the node.
    // What a create op was told it made, held until the pane inside it turns up.
    //
    // A `managed` ack answers on the socket before the sweep that finds the pane, so there is
    // nothing to open at the moment the sheet closes — which is why a new workspace used to appear
    // at the foot of the herd and stay there. Nothing here writes to herdr: opening a pane is a
    // watch and a screen, never a `focus` (rule 3).
    private var creating: Creating? = null

    private class Creating(val id: String, val deadline: Double, val splitFrom: String? = null, val stacked: Boolean = false)

    // What the mosaic is to show the next time it composes, handed over here because the mosaic's
    // own state lives in its module and the ack that decides it arrives in this one.
    var mosaicSeed: MosaicSeed? by mutableStateOf(null)
        private set

    fun clearMosaicSeed() {
        mosaicSeed = null
    }

    // Held for a bounded time rather than until the next patch. A structural op is **not** settled
    // before its ack — only the session ops are, and they reconcile the herd first (`spawn_settle`)
    // — so the pane arrives on whatever sweep or `workspace.created` event notices it, and an
    // unrelated patch can easily land in front of it. Held for ever is the other failure: these ids
    // come round again, and an intent nobody cancelled would one day open a pane the operator did
    // not ask for.
    fun opening(id: String?) {
        expect(id?.let { Creating(it, wallClockMillis() + CREATE_OPEN_WINDOW_MS) })
    }

    fun openingSplit(source: String, created: String, direction: SplitDirection) {
        expect(
            Creating(
                created,
                wallClockMillis() + CREATE_OPEN_WINDOW_MS,
                splitFrom = source,
                stacked = direction == SplitDirection.Down,
            ),
        )
    }

    // A session op settles the herd before it acks (`spawn_settle`), so the pane may already be in
    // hand, and no later frame is owed to open it.
    private fun expect(wanted: Creating?) {
        creating = wanted
        openWhenItArrives(store.herd.value)
    }

    private fun openWhenItArrives(herd: Herd) {
        val wanted = creating ?: return
        if (!herd.known) return
        val pane = herd.createdPane(wanted.id)
        if (pane == null) {
            if (wallClockMillis() > wanted.deadline) creating = null
            return
        }
        creating = null
        val from = wanted.splitFrom
        if (from == null) {
            openPane(pane.id)
            return
        }
        val tab = herd.tabOf(pane.id).map { it.id }
        mosaicSeed = if (from in tab) MosaicSeed(tab, false) else MosaicSeed(listOf(from, pane.id), wanted.stacked)
        go(Screen.Mosaic)
    }

    // A tab whole, drawn as it is split. Only where there is room for it: a phone flips between the
    // tab's panes instead.
    fun openTab(paneId: String) {
        val tab = store.herd.value.tabOf(paneId).map { it.id }
        if (tab.size < 2) return
        mosaicSeed = MosaicSeed(tab, false)
        go(Screen.Mosaic)
    }

    private fun reconcileNotifications(herd: Herd) {
        if (!herd.known) return
        // A pane on the screen is a pane being read. Two cases need it here rather than in
        // `openPane`: one opened from a notification *before* the herd arrived, which `openPane`
        // had nothing to mark; and one already open when the agent in it finishes, which is
        // somebody watching it happen. herdr can say `done` for either (#399), and a notification
        // about the pane already filling the screen is the app talking to itself.
        for (pane in onScreen()) seenDone.saw(store.paneInfo(pane))
        tellNodeRead(herd)
        val blocked = store.blocked().isNotEmpty()
        val done = herd.unreadDone(seenDone).isNotEmpty()
        push.reconcile(blocked, done, herd.anyAdoptionFailing)
        notices?.reconcile(blocked, done, herd.anyAdoptionFailing)
    }

    private fun onScreen(): List<String> = when (val current = screen) {
        is Screen.Pane -> listOf(current.paneId)
        Screen.Mosaic -> mosaicShowing
        else -> emptyList()
    }

    private var mosaicShowing: List<String> = emptyList()

    var mosaicFocus: String? by mutableStateOf(null)
        private set

    // The pane a key or a command acts on: the one on screen, or the mosaic's focused cell.
    val paneInHand: String? get() = when (val current = screen) {
        is Screen.Pane -> current.paneId
        Screen.Mosaic -> mosaicFocus
        else -> null
    }

    fun showing(panes: List<String>, focused: String? = null) {
        mosaicShowing = panes
        mosaicFocus = focused
        if (screen == Screen.Mosaic) looksAt(focused)
        reconcileNotifications(store.herd.value)
    }

    // Finishes told to the node on this socket. The node publishes a read finish as `idle`, so a
    // pane still `done` here and read here is one it has not heard about — read while offline, or
    // before it could be told — and saying so again on every herd frame until it answers would be
    // a frame per pane per update to a node too old to know the verb.
    private val toldNode = HashSet<Pair<String, String?>>()

    private fun tellNodeRead(herd: Herd) {
        if (store.status.value !is ConnectionStatus.Live) return
        for (pane in herd.readDone(seenDone)) {
            if (toldNode.add(pane.id to pane.updatedAt)) connection.send(ClientMsg.DoneRead(pane.id, pane.updatedAt))
        }
    }

    // Last in the class on purpose: an Unconfined collector runs its first emission inside the
    // constructor, and `adoptRememberedView` reads `screen`.
    init {
        // A socket that went took every lease on it with it, and the node put every held pane back
        // as it did. Going on believing they are held would mean the next view of one claiming
        // nothing at all.
        scope.launch {
            store.status.collect {
                if (it !is ConnectionStatus.Live) {
                    matches.disconnected()
                    toldNode.clear()
                    resumes.disconnected()
                    filtering.disconnected()
                    away.dropped()
                    pulls.dropped()
                    branchPulls.dropped()
                    autos.dropped()
                } else {
                    containers.reconnected()
                    askResumes(store.herd.value)
                    filtering.herd(store.herd.value)
                    answerLinked()
                    notices?.connected(store.hello.value?.caps?.notices == true)
                    watchPulls()
                }
            }
        }
        scope.launch { store.notices.collect { notices?.take(it) } }
        // A claim is believed when the node answers it and not before — see `MatchHolds`.
        scope.launch { store.acks.collect(matches::acked) }
        scope.launch { store.holdsLost.collect(matches::lost) }
        scope.launch {
            store.copied.collect {
                val herd = store.herd.value
                val node = herd.panes.firstOrNull { p -> p.id == it.pane }?.nodeId
                val machine = herd.nodes.firstOrNull { n -> n.id == node }?.name ?: "Another machine"
                copies.arrived(machine, it.text, it.bytes, store.looking.value.shown)
            }
        }
        scope.launch {
            store.looking.collect {
                if (!it.shown) matches.hidden()
                looked(it.shown)
                watchPulls()
            }
        }
        scope.launch { store.visits.collect { sessions.told(it.at, it.rests) } }
        scope.launch { store.prefs.collect { adoptRememberedView() } }
        scope.launch {
            store.herd.collect {
                reattach(it)
                leaveClosedPane(it)
                followLaunchedAgent(it)
                openWhenItArrives(it)
                reconcileNotifications(it)
                keepDismissed(dismissed.prune(it))
                askResumes(it)
                filtering.herd(it)
                sessions.moved(it.withoutReadDone(seenDone))
            }
        }
        scope.launch { store.managed.collect { ack -> ack?.let(::quickSessionAcked) } }
        scope.launch { store.acks.collect(containers::acked) }
        scope.launch {
            store.docker.collect {
                when (it) {
                    is ServerMsg.DockerDetail -> containers.pushed(it)
                    is ServerMsg.DockerError -> containers.ended(it)
                    else -> Unit
                }
            }
        }
        scope.launch { store.acks.collect(resumes::acked) }
        scope.launch { store.acks.collect(::mcpInstalled) }
        scope.launch { store.acks.collect(filtering::acked) }
        scope.launch { store.acks.collect(away::acked) }
        scope.launch { store.acks.collect(pulls::acked) }
        scope.launch { store.pulls.collect(pulls::pushed) }
        scope.launch { store.acks.collect(branchPulls::acked) }
        scope.launch { store.acks.collect(autos::acked) }
    }
}

private class PrefsAgentArgs(private val prefs: Prefs) : AgentArgs {
    override fun get(kind: String): String = prefs.get(KEY_AGENT_ARGS + kind).orEmpty()
    override fun remember(kind: String, text: String?) = prefs.set(KEY_AGENT_ARGS + kind, text)
}
