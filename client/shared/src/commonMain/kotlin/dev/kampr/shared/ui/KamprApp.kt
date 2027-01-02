package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.ListView
import dev.kampr.shared.model.TriageItem
import dev.kampr.shared.model.gone
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.saidOutLoud
import dev.kampr.shared.model.saysAlready
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.model.tabOf
import dev.kampr.shared.model.withoutReadDone
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.AttachmentSlice
import dev.kampr.shared.net.AuthApi
import dev.kampr.shared.net.DeviceRecord
import dev.kampr.shared.net.GATE_HEADER
import dev.kampr.shared.net.SetupStatus
import dev.kampr.shared.net.UploadResult
import dev.kampr.shared.net.UploadSource
import dev.kampr.shared.net.decodeListing
import dev.kampr.shared.net.lsAttachmentId
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.platform.hardKeyboardAttached
import dev.kampr.shared.platform.openDownload
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprTheme
import dev.kampr.shared.theme.ThemeId
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.groundOf
import dev.kampr.shared.theme.modeOf
import dev.kampr.shared.wire.AwayAgent
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.Security
import dev.kampr.shared.wire.waiting
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
fun KamprApp(
    surfaces: PaneSurfaces = FallbackSurfaces,
    deepLink: DeepLink? = null,
    mosaic: MosaicHost = NoMosaic,
) {
    val scope = rememberCoroutineScope()
    val state = remember { AppState(scope) }
    LaunchedEffect(state) { state.start() }
    DisposableEffect(state) { onDispose { state.close() } }
    LaunchedEffect(deepLink) {
        deepLink?.theme?.let { key -> ThemeId.entries.firstOrNull { it.key == key }?.let(state::selectTheme) }
        deepLink?.mode?.let { key -> state.selectMode(modeOf(key)) }
        if (deepLink?.pair != null) state.go(Screen.Setup)
        deepLink?.approval?.let { state.followApproval(it, Decision.of(deepLink.decision)) }
    }

    val deviceClock = remember { mutableStateOf(wallClockMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            deviceClock.value = wallClockMillis()
            delay(20_000)
        }
    }
    val now = remember(state) { { deviceClock.value + state.clockOffsetMs } }

    var pairingCode by remember { mutableStateOf<String?>(null) }
    var authFailure by remember { mutableStateOf<String?>(null) }
    val connectionStatus by state.store.status.collectAsState()

    // Every one of these ran through `runCatching{}.getOrNull()` against a route the node has
    // never had, so a refusal and a success looked identical. They do not any more.
    suspend fun <T> withApi(block: suspend (AuthApi) -> T): T? {
        val target = state.endpoint ?: return null
        return block(AuthApi(state.http, target))
    }

    val auth = AuthSurface(
        setup = state.setup,
        devices = state.devices,
        currentDeviceId = state.deviceId,
        pairingCode = pairingCode,
        failure = authFailure,
        onPairingCode = {
            scope.launch {
                val code = withApi { it.pairingCode() }
                pairingCode = code
                if (code == null) authFailure = "This node refused to mint a pairing code."
            }
        },
        onRevoke = { id ->
            scope.launch {
                if (withApi { it.revoke(id) } != true) authFailure = "That device was not revoked."
                state.describeNode(again = true)
            }
        },
        onRenew = { id ->
            scope.launch {
                if (withApi { it.renew(id) } != true) authFailure = "That device was not renewed."
                state.describeNode(again = true)
            }
        },
        onDismissFailure = { authFailure = null },
        onSignOut = {
            state.signOut()
            state.go(Screen.Setup)
        },
    )

    val browser = LocalUriHandler.current
    SideEffect { state.browse = browser::openUri }
    val deck = remember(state) { CommandDeck(state, mosaic.available) }
    val looking by state.store.looking.collectAsState()
    LaunchedEffect(state, looking) { if (looking.shown) state.away.look(now()) }
    BoxWithConstraints(Modifier.fillMaxSize().noticed(remember(state) { { state.away.look(now()) } })) {
        val breakpoint = breakpointOf(maxWidth, maxHeight)
        val scale = if (breakpoint == Breakpoint.Desktop) TypeScale.Desk else TypeScale.Phone
        KamprTheme(state.theme, scale, groundOf(state.themeMode), state.terminalFont, state.codeFont) {
            CompositionLocalProvider(
                // Provided once, here, so a screen cannot forget it — and so a test can put the
                // system bars back, which is the only way this suite can see them at all.
                LocalSafeArea provides systemSafeArea(),
                // Read here so every layout under it gets one answer, and so Android's
                // configuration — which moves when a keyboard case is docked — has one place to be
                // watched from. What a layout must not do with it is take a key row back off the
                // screen; `keyRowNeeded` is the rule that holds it.
                LocalHardKeyboard provides hardKeyboardAttached(),
                LocalPaneIo provides remember(state) { AppPaneIo(state) },
                LocalConnectionStatus provides connectionStatus,
                LocalLooking provides state.store.looking.collectAsState().value,
                LocalManage provides remember(state) { AppManage(state) },
                LocalMosaic provides remember(state, mosaic) {
                    if (mosaic.available) ({ state.go(Screen.Mosaic) }) else null
                },
                LocalFleet provides remember(state) { { state.go(Screen.Fleet) } },
                LocalKeystrokeMs provides state.store.keystrokeMs.collectAsState().value,
                LocalCovered provides (state.sheet != null || state.files.isNotEmpty() || state.map.open),
                LocalHerdFilters provides state.filtering,
            ) {
                PaletteHost(
                    items = {
                        paletteItems(
                            state.store.herd.value.withoutReadDone(state.seenDone),
                            mosaic = mosaic.available,
                            canCreate = state.store.canManage,
                            canBrowse = !state.store.readOnly,
                            filter = state.filtering.filters.active,
                            pulls = state.listsPulls,
                            autos = state.listsAutos,
                        )
                    },
                    onPick = { target ->
                        when (target) {
                            is PaletteTarget.OpenPane -> state.openPane(target.paneId)
                            is PaletteTarget.Go -> state.visit(target.screen, now())
                            is PaletteTarget.NewOn -> state.openSheet(Sheet.New(target.nodeId, null))
                            is PaletteTarget.Files -> state.open(target.place)
                            is PaletteTarget.Container -> state.openContainer(target.nodeId, target.containerId)
                            is PaletteTarget.Run -> Unit
                            is PaletteTarget.Focus -> state.filtering.focus(target.terms)
                            is PaletteTarget.Stand -> state.filtering.stand(target.terms)
                            is PaletteTarget.Hit -> state.openHit(target.row, target.query)
                        }
                    },
                    modifier = Modifier.fillMaxSize(),
                    deck = deck,
                    offers = ::filterOffers,
                    search = state.filtering,
                ) {
                    AppScaffold(state, breakpoint, surfaces, mosaic, now, auth, connectionStatus, deepLink)
                }
            }
        }
    }
}

internal fun AppState.visit(screen: Screen, now: Double) = when (screen) {
    Screen.Away -> openAway(now)
    Screen.Pulls -> openPulls()
    else -> go(screen)
}

// The node's auth surface as one screen sees it. Eight parameters threaded through two layouts
// was the alternative, and every one of them is about the same three HTTP calls.
internal class AuthSurface(
    val setup: SetupStatus?,
    val devices: List<DeviceRecord>,
    val currentDeviceId: String?,
    val pairingCode: String?,
    val failure: String?,
    val onPairingCode: () -> Unit,
    val onRevoke: (String) -> Unit,
    val onRenew: (String) -> Unit,
    val onDismissFailure: () -> Unit,
    val onSignOut: () -> Unit = {},
)

internal class AppPaneIo(private val state: AppState) : PaneIo {
    override fun send(msg: ClientMsg) = state.connection.send(msg)
    override fun prefs(paneId: String) = state.store.prefsFor(paneId)
    override fun info(paneId: String) = state.store.paneInfo(paneId)
    override val readOnly: Boolean get() = state.store.readOnly
    override val confirmsByDefault: Boolean get() = state.confirmRisky
    override fun echoed(paneId: String, ms: Long) = state.store.echoed(paneId, ms)
    override val searchesTranscript: Boolean get() = state.store.hello.value?.caps?.convoFind == true
    override fun show(view: PaneView) = state.setPaneView(view)
    override suspend fun claimMatch(paneId: String, cols: Int, rows: Int, grow: Boolean) = state.claimMatch(paneId, cols, rows, grow)
    override val growsPanes: Boolean get() = state.store.hello.value?.caps?.paneGrow == true
    override fun releaseMatch(paneId: String, linger: Boolean) = state.releaseMatch(paneId, linger)
    override fun holdsLost() = state.holdsLost
    override fun reflow(paneId: String, cols: Int?) = state.connection.reflow(paneId, cols)
    override suspend fun attachment(paneId: String, id: String) = state.attachments(AttachmentBytes.Failed(UNCONNECTED)) { fetch(paneId, id) }

    // Asked with the folder's listing, which has always carried it.
    override suspend fun repoOf(paneId: String, dir: String) = (attachment(paneId, lsAttachmentId(dir)) as? AttachmentBytes.Ok)?.let { decodeListing(it.bytes)?.repo }

    override suspend fun range(paneId: String, id: String, start: Long, endInclusive: Long) = state.attachments(AttachmentSlice.Failed(UNCONNECTED)) { range(paneId, id, start, endInclusive) }

    override suspend fun download(paneId: String, id: String, name: String) = state.attachments<String?>(null) { download(paneId, id) { mime -> openDownload(name, mime) } }

    override suspend fun streamUrl(paneId: String, id: String) = state.attachments<String?>(null) { streamUrl(paneId, id) }

    override val streamHeaders: Map<String, String> get() = state.endpoint?.gate?.let { mapOf(GATE_HEADER to it) }.orEmpty()

    override suspend fun upload(paneId: String, dir: String, name: String, source: UploadSource, progress: (Long) -> Unit) = state.attachments<UploadResult>(UploadResult.Failed(UNCONNECTED)) { upload(paneId, dir, name, source, progress) }
}

private const val UNCONNECTED = "This device is not connected to a node."

@Composable
internal fun AppScaffold(
    state: AppState,
    breakpoint: Breakpoint,
    surfaces: PaneSurfaces,
    mosaic: MosaicHost,
    now: () -> Double,
    auth: AuthSurface,
    connectionStatus: ConnectionStatus,
    deepLink: DeepLink?,
) {
    val forwards = state.store.hello.collectAsState().value?.caps?.forward == true
    CompositionLocalProvider(LocalForwards provides remember(state, forwards) { AppForwards(state, forwards) }) {
        ScaffoldBody(state, breakpoint, remember(surfaces) { ForwardingSurfaces(surfaces) }, mosaic, now, auth, connectionStatus, deepLink)
    }
}

@Composable
private fun ScaffoldBody(
    state: AppState,
    breakpoint: Breakpoint,
    surfaces: PaneSurfaces,
    mosaic: MosaicHost,
    now: () -> Double,
    auth: AuthSurface,
    connectionStatus: ConnectionStatus,
    deepLink: DeepLink?,
) {
    val tokens = Kampr.tokens
    val served = state.store.herd.collectAsState()
    // One place, so the mark, the spoken status and the sections all agree
    // about a pane whose `done` the operator has already read.
    val herd by remember(state) { derivedStateOf { served.value.withoutReadDone(state.seenDone) } }
    // A pane id is never reissued, so a pane the herd has dropped is only growth in the set.
    LaunchedEffect(served.value.panes.size, served.value.known) {
        if (served.value.known) state.seenDone.keep(served.value)
    }
    val hello by state.store.hello.collectAsState()
    val rtt = state.store.localRttMs.collectAsState()
    val localRtt = remember(rtt) { { rtt.value } }
    val book by state.store.book.collectAsState()
    val security = hello?.security ?: Security()
    // Off the store, not off `hello`: the role can move on a live socket and every affordance
    // below has to move with it.
    val readOnly = state.store.readOnly
    val failure by state.store.failure.collectAsState()
    // A stored token the node will not have. Not a frame — the socket never opened to carry one —
    // so it rides on the connection status, and it leads somewhere rather than only saying so.
    val refused = connectionStatus as? ConnectionStatus.Refused
    // `served` is read only to depend on it: the store's own herd is a flow, which no snapshot sees.
    val triage by remember(state) {
        derivedStateOf {
            served.value
            state.triage()
        }
    }
    val approvals = state.store.approvals.collectAsState()
    val waiting by remember(state, now) { derivedStateOf { approvals.value.waiting(now()) } }
    val asks = if (state.store.decides) Asks(waiting, herd.nodes, state::decide) else NO_ASKS
    val side = state.pulls.pulls?.takeIf { state.pullsListed }?.let { SidePulls(it, herd::sessionsOf, state::openPulls) }
    val listing = with(state.sessions) {
        HerdListing(if (view == ListView.Pulls && side == null) ListView.Sessions else view, sections, ::heat, quietOpen, ::show, ::unfoldQuiet, side)
    }
    val news = newsOf(herd, triage, asks)
    val openNews = { state.openAway(now()) }
    // Two independent answers, both required: this origin can carry a WebAuthn RP ID, and this
    // platform has an authenticator at all. Absent rather than present-and-failing.
    val offersPasskeys = (security.passkeys || auth.setup?.passkeys == true) && state.passkeysUsable
    val passkeys = if (offersPasskeys) state::enrolPasskey else null
    val passkeySignIn = if (offersPasskeys) state::signInWithPasskey else null
    val install = if ((security.installable || auth.setup?.installable == true) && state.installable) {
        state::install
    } else {
        null
    }

    // The window is what knows the size, and `openPane` is reached from taps all over the app —
    // so the flag lives on the state rather than being threaded through every call site.
    SideEffect { state.compact = breakpoint != Breakpoint.Desktop }

    // The sidebar's own order, never the node's: that lists panes as it holds them, and a
    // fleet run's pty, which is on nobody's desk, is often the newest thing it holds.
    fun firstPane() = state.store.triage().firstOrNull { it.pane.fleet == null }?.pane
        ?: herd.groups().firstNotNullOfOrNull { it.panes.firstOrNull() }

    // Not keyed on the breakpoint: a link is followed when it arrives, and a rotation is not one.
    LaunchedEffect(herd.known, deepLink) {
        val target = screenNamed(deepLink?.screen)
        val view = when (deepLink?.view) {
            "terminal" -> PaneView.Terminal
            "conversation" -> PaneView.Conversation
            "split" -> PaneView.Split
            else -> null
        }
        if (target != null) {
            state.visit(target, now())
        } else if (deepLink?.view != null || deepLink?.pane != null) {
            val linked = deepLink.pane
                ?.let { needle -> herd.panes.firstOrNull { it.id.contains(needle) || (it.workspace ?: "") == needle } }
            (linked ?: firstPane())?.let { state.openPane(it.id, view) }
        }
    }

    // A view, not a layout: whatever this device last chose for that pane, and the terminal when it
    // has chosen nothing. Opening every pane in Split made the choice unkeepable — the next open
    // overwrote it — and is the wrong answer for most panes.
    LaunchedEffect(breakpoint, herd.known, deepLink) {
        val asked = screenNamed(deepLink?.screen) == Screen.Herd
        if (breakpoint == Breakpoint.Desktop && state.screen is Screen.Herd && !asked) firstPane()?.let { state.land(it.id) }
    }

    SystemBack(state, breakpoint)

    fun answer(paneId: String, key: String, id: String?) {
        state.connection.send(ClientMsg.Answer(paneId, key, id))
    }

    // A pane is never given a slot: its surfaces hold a live grid and a transcript that must open
    // on what the pane is now, not on what it was the last time somebody looked.
    val kept = rememberKept(lineage(state.screen).map(Screen::toString))

    @Composable
    fun Screens(wide: Boolean, pane: @Composable (Screen.Pane) -> Unit, home: @Composable () -> Unit) {
        val screen = state.screen
        CompositionLocalProvider(LocalPageWide provides wide) {
            kept.Keep(screen.takeUnless { it is Screen.Pane }?.toString()) {
                when (screen) {
                    is Screen.Pane -> pane(screen)

                    Screen.Setup -> SetupScreen(
                        status = auth.setup,
                        security = security,
                        running = connectionStatus is ConnectionStatus.Live,
                        endpoint = state.endpoint,
                        nodes = herd.orderedNodes(),
                        pairingCode = auth.pairingCode,
                        pairingError = state.pairingError,
                        onConnect = state::useEndpoint,
                        onPairingCode = auth.onPairingCode,
                        onDevices = { state.go(Screen.Devices) },
                        onAgents = { state.go(Screen.Agents) }.takeIf { state.store.decides },
                        onPulls = state::openPulls.takeIf { state.listsPulls },
                        onAutomations = { state.go(Screen.Automations) }.takeIf { state.listsAutos },
                        onAppearance = { state.go(Screen.Appearance) },
                        onNotifications = { state.go(Screen.Notifications) },
                        onKeyboard = { state.go(Screen.Keyboard) },
                        confirmRisky = state.confirmRisky,
                        onConfirmRisky = state::confirmRisky,
                        onPasskeys = passkeys,
                        onPasskeySignIn = passkeySignIn,
                        onInstall = install,
                        recentAddresses = state.recentAddresses,
                        offeredCode = deepLink?.pair,
                        wide = wide,
                    )

                    Screen.Devices -> DevicesScreen(
                        auth.devices,
                        auth.currentDeviceId,
                        now(),
                        { state.go(Screen.Setup) },
                        auth.onRevoke,
                        auth.onRenew,
                        onSignOut = auth.onSignOut,
                    )

                    Screen.Agents -> AgentsRoute(state, herd.orderedNodes(), now())

                    Screen.Appearance -> AppearanceScreen(
                        state.theme.id,
                        state.themeMode,
                        state::selectTheme,
                        state::selectMode,
                        state::selectTerminalFont,
                        state::selectCodeFont,
                        onBack = { state.go(Screen.Setup) },
                        search = state.filtering.search,
                        onSearch = state.filtering::useSearch,
                        copies = state.copies,
                        pulls = state.pullsBeside.takeIf { state.pushesPulls },
                        onPulls = state::putPullsBeside,
                    )

                    Screen.Notifications -> NotificationsScreen(state, herd.panes, onBack = { state.go(Screen.Setup) })

                    Screen.Fleet -> FleetScreen(
                        herd = herd,
                        breakpoint = breakpoint,
                        onOpenPane = state::openPane,
                        onAnswer = state::answerFleet,
                        onStop = { state.manage(ManageOp.FleetStop(it)) },
                        onRun = { state.runFleet(it) },
                        canRun = !readOnly && state.store.canManage,
                        book = book,
                        onBook = state::manage,
                        onForget = { state.manage(ManageOp.FleetForget(it)) },
                    )

                    Screen.Away -> AwayScreen(
                        state.away,
                        herd,
                        triage,
                        asks,
                        now(),
                        AwayActions(
                            onClose = state::closeAway,
                            onOpen = state::openPane,
                            onDismiss = state::dismiss,
                            onApprove = { item: TriageItem -> answer(item.pane.id, "1", item.questionId) }.takeIf { !readOnly },
                            onDiff = { agent: AwayAgent, root: String -> state.open(FilesPlace.Repo(nodeOfPane(agent.pane), agent.pane, root)) }.takeIf { !readOnly },
                            onSummarise = state.away::summarise.takeIf { !readOnly },
                        ),
                        wide,
                    )

                    Screen.Pulls -> PullsRoute(state, herd, now())

                    Screen.Automations -> AutosRoute(state, herd, now())

                    is Screen.Automate -> AutoThingRoute(state, screen, herd, now(), breakpoint)

                    is Screen.RuleEditor -> RuleEditorRoute(state, screen, herd, now(), breakpoint)

                    Screen.Keyboard -> KeyboardScreen(LocalCommandDeck.current, onBack = { state.go(Screen.Setup) })

                    Screen.Herd, Screen.Mosaic -> home()
                }
            }
        }
    }

    @Composable
    fun Phone(landscape: Boolean) = PhoneScaffold(breakpoint, state.screen, state::selectTab) {
        Screens(
            wide = false,
            pane = { screen ->
                PaneScreenMobile(
                    pane = state.store.pane(screen.paneId),
                    info = state.store.paneInfo(screen.paneId),
                    gone = herd.gone(screen.paneId),
                    view = screen.view,
                    surfaces = surfaces,
                    landscape = landscape,
                    readOnly = readOnly,
                    onBack = state::back,
                    backLabel = when (screen.from) {
                        Screen.Fleet -> "Back to Fleet"
                        Screen.Away -> "Back to what happened"
                        Screen.Pulls -> "Back to pull requests"
                        Screen.Automations -> "Back to automations"
                        else -> "Back to the herd"
                    },
                    onView = state::setPaneView,
                    tab = herd.tabOf(screen.paneId),
                    onTab = state::openPane,
                    onMap = state::openMap,
                )
            },
        ) {
            if (landscape) {
                HerdLandscape(
                    herd, connectionStatus, now, localRtt, state::openPane,
                    onResync = { state.connection.send(ClientMsg.Resync) },
                    scroll = state.herdScroll,
                    folds = state.folds,
                    onFold = state::fold,
                    onArea = state::showArea,
                    listing = listing,
                    news = news,
                    onNews = openNews,
                )
            } else {
                HerdPortrait(
                    herd, connectionStatus, now, localRtt, state::openPane,
                    onResync = { state.connection.send(ClientMsg.Resync) },
                    scroll = state.herdScroll,
                    folds = state.folds,
                    onFold = state::fold,
                    onArea = state::showArea,
                    listing = listing,
                    news = news,
                    onNews = openNews,
                )
            }
        }
    }

    // A sheet is modal, and a screen reader has no idea unless the screen behind it stops being
    // readable. Clearing the subtree is what a focus trap buys, without turning a sheet that is
    // deliberately part of the same window into a platform dialog.
    val modal = state.sheet != null || state.files.isNotEmpty() || state.map.open
    fun Modifier.behindSheet(): Modifier = if (modal) clearAndSetSemantics { } else this

    // Paid for once, at the root, because the keyboard covers the window rather than resizing it:
    // `enableEdgeToEdge` means `adjustResize` no longer moves anything, so every surface that ends
    // at the bottom of the window ends up underneath the keys. The conversation's reply box did.
    //
    // Here rather than per screen: this box is the only thing in the app that reaches the bottom
    // of the window, so the inset applies without a subtraction, and everything inside — the
    // bottom navigation, a sheet's fields, the pane's own key row — is measured against a window
    // that already stops at the keyboard, and against system furniture the keys have already
    // taken.
    val filesNav = remember(state) { AppFilesNav(state) }
    CompositionLocalProvider(
        LocalOpenPlace provides remember(state) { state::open },
        LocalReadingWidth provides state.reading,
        LocalDiffLayout provides state.diffs,
        LocalRepoDesk provides remember(state) { AppRepoDesk(state) },
        LocalSay provides remember(state) { state.copies::say },
    ) {
        KeyboardFloor(Modifier.fillMaxSize().background(tokens.color.bg)) {
            // On a phone the mosaic is the window. A desk has the room for it beside the sidebar.
            if (state.screen is Screen.Mosaic && breakpoint != Breakpoint.Desktop) {
                mosaic.Mosaic(state, breakpoint, surfaces, Modifier.fillMaxSize().behindSheet())
                // Every pane at once, so there is no pane here the operator is not on.
                failure?.let { ErrorStrip(it.message, it.code, state.store::dismissFailure) }
                refused?.let { RefusedNotice(it.reason) { state.go(Screen.Setup) } }
                state.note?.takeIf { it.refused }?.let { ErrorStrip(it.message, it.code, state::dismissNote) }
                state.store.roleNote?.let { RoleNotice(it, state.store::dismissRoleNote) }
                CopiedNotice(state.copies)
                ManageLayer(state, herd, breakpoint, surfaces)
                FilesLayer(state, surfaces, filesNav)
                return@KeyboardFloor
            }
            Box(Modifier.fillMaxSize().behindSheet()) {
                when (breakpoint) {
                    Breakpoint.Desktop -> Row(Modifier.fillMaxSize().screenInset(state.screen)) {
                        HerdSidebar(
                            herd = herd,
                            connection = connectionStatus,
                            now = now,
                            localRtt = localRtt,
                            activePaneId = (state.screen as? Screen.Pane)?.paneId,
                            deviceName = auth.devices.firstOrNull { it.id == auth.currentDeviceId }?.name ?: "this device",
                            // The role off the store, not off the greeting: this caption is the
                            // only place the desktop says what this device may do.
                            deviceDetail = hello?.let { "${state.store.role} access · ${it.build}" } ?: "not connected",
                            onOpenPane = { state.openPane(it) },
                            onSettings = { state.go(Screen.Setup) },
                            onResync = { state.connection.send(ClientMsg.Resync) },
                            collapsed = state.sidebarCollapsed,
                            onCollapsed = state::collapseSidebar,
                            scroll = state.herdScroll,
                            folds = state.folds,
                            onFold = state::fold,
                            onArea = state::showArea,
                            listing = listing,
                            news = news,
                            onNews = openNews,
                            newsOpen = state.screen == Screen.Away,
                        )
                        ScreenBody(
                            Modifier.weight(1f).fillMaxSize(),
                            bottomChrome(breakpoint, state.screen),
                            screenSelects(state.screen),
                        ) {
                            if (state.screen is Screen.Mosaic) {
                                mosaic.Mosaic(state, breakpoint, surfaces, Modifier.fillMaxSize())
                                return@ScreenBody
                            }
                            Screens(
                                wide = true,
                                pane = { screen ->
                                    PaneScreenDesktop(
                                        pane = state.store.pane(screen.paneId),
                                        info = state.store.paneInfo(screen.paneId),
                                        gone = herd.gone(screen.paneId),
                                        view = screen.view,
                                        surfaces = surfaces,
                                        readOnly = readOnly,
                                        onView = state::setPaneView,
                                        tab = herd.tabOf(screen.paneId),
                                        onTab = state::openPane,
                                        onSideBySide = if (mosaic.available) ({ state.openTab(screen.paneId) }) else null,
                                    )
                                },
                            ) { EmptyDetail(connectionStatus) }
                        }
                    }

                    // The nav lived in the Portrait branch alone, so a phone held sideways — a
                    // first-class layout — could reach Setup, Devices, Appearance and Notifications
                    // from nowhere at all. It stays off a pane, where every row of height is the
                    // terminal's and `onBack` already leads out.
                    Breakpoint.Landscape -> Phone(landscape = true)

                    Breakpoint.Portrait -> Phone(landscape = false)
                }
            }

            PaneMapLayer(state, herd, breakpoint, surfaces)

            // Loud only about the pane in hand or the node it is on. Everything else is said quietly
            // where it belongs — the herd screen's offline dot, or the pane's own surface when the
            // operator opens it — rather than over whatever they are doing on another machine.
            failure?.takeIf { !herd.saysAlready(it) && (state.screen is Screen.Mosaic || saidOutLoud(it, (state.screen as? Screen.Pane)?.paneId)) }?.let {
                // `pane` on this one carries the workspace the close named, which is the only place
                // the target survives — the sheet that sent it is long gone by the time it is refused.
                val target = it.takeIf { f -> f.code == "workspace_group_close_required" }?.pane
                if (target != null) {
                    GroupCloseNotice(
                        it.message,
                        onCloseGroup = {
                            state.manage(ManageOp.Close(target, group = true))
                            state.store.dismissFailure()
                        },
                        onDismiss = state.store::dismissFailure,
                    )
                } else {
                    ErrorStrip(it.message, it.code, state.store::dismissFailure)
                }
            }
            refused?.let { RefusedNotice(it.reason) { state.go(Screen.Setup) } }
            auth.failure?.let { ErrorStrip(it, "auth", auth.onDismissFailure) }
            state.note?.let {
                if (it.refused) {
                    ErrorStrip(it.message, it.code, state::dismissNote)
                } else {
                    NoteStrip(it.message, state::dismissNote)
                }
            }
            // A demotion or a promotion that landed on this socket. Nothing the operator did caused
            // it, so it is said here rather than discovered by pressing a control that has gone.
            state.store.roleNote?.let { RoleNotice(it, state.store::dismissRoleNote) }
            CopiedNotice(state.copies)
            ManageLayer(state, herd, breakpoint, surfaces)
            FilesLayer(state, surfaces, filesNav)
        }
    }
}

// What the system draws over, kept off every screen but the pane.
//
// The terminal paints to the edges on purpose and its own chrome decides where its controls sit,
// so padding it here would take that away; it reads `LocalSafeArea` itself. Everything else is a
// scrolling column of text that has no business under the clock — or, rotated with three-button
// navigation, under the navigation bar that has moved to the side of the screen. Chrome that
// carries the bar colour at an edge this box never takes — the bottom navigation — pays for its
// own instead, so its ground still runs under what the system draws.
// The sidebar is not one of them: it sits inside this box on the desktop column, and adding the
// top inset again there stood the app's own name two status bars down on every non-pane screen.
//
// Never the bottom: whatever is below this box is the thing that owes the gesture handle.
@Composable
internal fun Modifier.screenInset(screen: Screen): Modifier {
    // Padded with zero rather than returned untouched: `screenInset` is the one modifier on this
    // node that changes with the screen, and a chain that changes *shape* leaves the node holding
    // the position the last screen put it at. A pane then reported itself one status bar below the
    // place it drew, and every popup anchored to it — selection handles, the text toolbar — landed
    // there. 172 px on a Pixel 10 Pro. One shape, and the staleness has nowhere to live.
    val safe = LocalSafeArea.current
    val pane = screen is Screen.Pane || screen is Screen.Mosaic
    return absolutePadding(
        left = if (pane) 0.dp else safe.left,
        top = if (pane) 0.dp else safe.top,
        right = if (pane) 0.dp else safe.right,
    )
}

@Composable
private fun EmptyDetail(connectionStatus: ConnectionStatus) {
    val tokens = Kampr.tokens
    Box(Modifier.fillMaxSize().background(tokens.color.surface2).readingOrder(1f), contentAlignment = Alignment.Center) {
        KText(connectionWord(connectionStatus) ?: "Pick a pane", tokens.type.caption, tokens.color.mute)
    }
}
