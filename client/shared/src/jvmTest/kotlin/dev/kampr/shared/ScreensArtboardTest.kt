package dev.kampr.shared

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.AgentGrant
import dev.kampr.shared.net.AuditEntry
import dev.kampr.shared.net.DeviceRecord
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.GrantRule
import dev.kampr.shared.net.SetupStatus
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.push.PushPlatform
import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.Shown
import dev.kampr.shared.theme.AllThemes
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.ThemeMode
import dev.kampr.shared.theme.ThemeSpec
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.AgentsActions
import dev.kampr.shared.ui.AgentsBoard
import dev.kampr.shared.ui.AgentsScreen
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AppearanceScreen
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CommandDeck
import dev.kampr.shared.ui.DevicesScreen
import dev.kampr.shared.ui.ErrorStrip
import dev.kampr.shared.ui.FleetScreen
import dev.kampr.shared.ui.GroupCloseNotice
import dev.kampr.shared.ui.KeyboardScreen
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPageWide
import dev.kampr.shared.ui.NoteStrip
import dev.kampr.shared.ui.NotificationsScreen
import dev.kampr.shared.ui.RefusedNotice
import dev.kampr.shared.ui.RemoteCopies
import dev.kampr.shared.ui.SetupScreen
import dev.kampr.shared.wire.FleetCommand
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Question
import dev.kampr.shared.wire.QuestionOption
import dev.kampr.shared.wire.Security
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

private const val NOW = GALLERY_NOW_SEC * 1000.0

private object Tray : Shade {
    override val takesWords = true
    override val inFront = false
    override val trays = true

    override fun show(slot: String, shown: Shown) = Unit

    override fun close(slot: String) = Unit
}

private object TrayPush : PushPlatform by NoPush() {
    override val shade = Tray
}

private val DEVICES = listOf(
    DeviceRecord("d1", "This laptop", role = "full", lastSeenAt = GALLERY_NOW_SEC - 40, origin = "https://kampr.comingclean.lan"),
    DeviceRecord("d2", "Phone", role = "full", lastSeenAt = GALLERY_NOW_SEC - 7200, origin = "android"),
    DeviceRecord("d3", "Old tablet", role = "readonly", expiresAt = GALLERY_NOW_SEC - 86_400, activeFlag = false),
)

private val GRANT = AgentGrant(
    DeviceRecord("g1", "Claude on workshop", role = "agent", lastSeenAt = GALLERY_NOW_SEC - 300),
    mode = "ask_new",
    rules = listOf(GrantRule("r1", "start", G_HUB, "~/dev/kampr"), GrantRule("r2", "input", G_SUN)),
)

private val ASKING = (Wire.decode(approvalsFrame(approvalJson("01A"))) as ServerMsg.Approvals).items

private val BOARD = AgentsBoard(
    listOf(GRANT),
    mapOf("g1" to listOf(AuditEntry(at = "2026-11-09T01:20:00Z", action = "start", detail = "cargo test"), AuditEntry(at = "2026-11-09T01:10:00Z", action = "refused", detail = "rm -rf /srv"))),
    ASKING.map { it.copy(grant = "Claude on workshop") },
    GALLERY_NODES,
)

private fun run(n: Int, node: String, cohort: String, command: String, state: String, code: Int? = null, question: Question? = null) = PaneInfo(
    id = "$node/fleet-$cohort-$n",
    nodeId = node,
    fleet = FleetInfo(cohort = cohort, command = command, state = state, exitCode = code, question = question, startedUnix = GALLERY_NOW_SEC - 90),
)

private val PROCEED = Question(prompt = ":: Proceed with installation? [Y/n]", shape = "confirm", options = listOf(QuestionOption("y", "Y"), QuestionOption("n", "n")), defaultKey = "y")

private val RUNS = Herd(
    nodes = GALLERY_NODES,
    panes = listOf(
        run(1, G_HUB, "c1", "sudo pacman -Syu", "waiting", question = PROCEED),
        run(2, G_SUN, "c1", "sudo pacman -Syu", "running"),
        run(3, G_NAS, "c1", "sudo pacman -Syu", "exited", 1),
        run(1, G_HUB, "c0", "df -h /", "exited", 0),
        run(2, G_SUN, "c0", "df -h /", "exited", 0),
    ),
    known = true,
)

private val BOOK = ServerMsg.FleetBook(
    recent = listOf(FleetCommand("r1", listOf("uptime"))),
    saved = listOf(FleetCommand("s1", listOf("df", "-h", "/"), label = "Disk space"), FleetCommand("s2", listOf("systemctl", "--failed"))),
)

private class Shot(val name: String, val content: @Composable (wide: Boolean, breakpoint: Breakpoint) -> Unit)

private val SCOPE = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)

private fun app(prefs: Prefs = MemoryPrefs()) = AppState(SCOPE, KamprStore(), prefs, null, TrayPush)

private val PAGES = listOf(
    Shot("settings") { wide, _ -> Settings(wide, running = true) },
    Shot("settings-unpaired") { wide, _ -> Settings(wide, running = false) },
    Shot("devices") { _, _ -> DevicesScreen(DEVICES, "d1", NOW, {}, {}, {}, onSignOut = {}) },
    Shot("agents") { _, _ -> AgentsScreen(BOARD, NOW, AgentsActions({}, { _, _ -> }, { _, _ -> }, {}, { _, _ -> })) },
    Shot("agents-none") { _, _ -> AgentsScreen(AgentsBoard(emptyList(), emptyMap(), emptyList(), GALLERY_NODES), NOW, AgentsActions({}, { _, _ -> }, { _, _ -> }, {}, { _, _ -> })) },
    Shot("notifications") { _, _ -> NotificationsScreen(app(), GALLERY_HERD.panes, {}) },
    Shot("appearance") { _, _ -> AppearanceScreen(themeOf("soft").id, ThemeMode.Dark, {}, {}, {}, {}, {}, copies = RemoteCopies()) },
    Shot("keyboard") { _, _ -> KeyboardScreen(CommandDeck(app(), mosaic = true), {}) },
    Shot("fleet") { _, breakpoint -> FleetScreen(RUNS, breakpoint, {}, { _, _ -> }, {}, {}, canRun = true, book = BOOK) },
    Shot("fleet-none") { _, breakpoint -> FleetScreen(Herd(GALLERY_NODES, known = true), breakpoint, {}, { _, _ -> }, {}, {}, canRun = true, book = BOOK) },
    Shot("strip-error") { _, _ -> Box(Modifier.fillMaxSize().background(Kampr.tokens.color.bg)) { ErrorStrip("That pane is not on this node any more.", "gone", {}) } },
    Shot("strip-note") { _, _ -> Box(Modifier.fillMaxSize().background(Kampr.tokens.color.bg)) { NoteStrip("Passkey enrolled. This device now signs in with it.", {}) } },
    Shot("strip-group") { _, _ -> Box(Modifier.fillMaxSize().background(Kampr.tokens.color.bg)) { GroupCloseNotice("Closing this workspace closes its 2 worktrees too.", {}, {}) } },
    Shot("strip-refused") { _, _ -> Box(Modifier.fillMaxSize().background(Kampr.tokens.color.bg)) { RefusedNotice("This device is not paired with this node any more.") {} } },
)

@Composable
private fun Settings(wide: Boolean, running: Boolean) = SetupScreen(
    status = SetupStatus("http://192.168.1.24:8790", devices = 3),
    security = Security(push = true),
    running = running,
    endpoint = Endpoint("http://192.168.1.24:8790", "tok"),
    nodes = GALLERY_NODES,
    pairingCode = "K7M2-9QXD".takeIf { running },
    pairingError = "Could not reach 192.168.1.24:8790".takeIf { !running },
    onConnect = {}, onPairingCode = {}, onDevices = {}, onAppearance = {}, onNotifications = {},
    onAgents = {},
    onConfirmRisky = {},
    onPasskeySignIn = {},
    recentAddresses = listOf("http://192.168.1.24:8790", "https://kampr.comingclean.lan"),
    wide = wide,
)

// Every screen that is not the herd or a pane, on a phone both ways up and beside a desk's sidebar.
class ScreensArtboardTest {
    private fun shoot(page: Shot, size: String, width: Dp, height: Dp, breakpoint: Breakpoint, spec: ThemeSpec = themeOf("soft"), ground: Ground = Ground.Dark) {
        val wide = breakpoint == Breakpoint.Desktop
        val file = File("build/artboards/screens/${page.name}-$size.png")
        val _ = render(width, height, spec, if (wide) TypeScale.Desk else TypeScale.Phone, file, ground) {
            CompositionLocalProvider(LocalHardKeyboard provides wide, LocalPageWide provides wide, LocalConnectionStatus provides ConnectionStatus.Live("full")) { page.content(wide, breakpoint) }
        }
        assertTrue(file.length() > 0)
    }

    @Test
    fun everyScreenInEveryShape() {
        for (page in PAGES) {
            shoot(page, "portrait", 390.dp, 1100.dp, Breakpoint.Portrait)
            shoot(page, "landscape", 844.dp, 390.dp, Breakpoint.Landscape)
            shoot(page, "desktop", 984.dp, 900.dp, Breakpoint.Desktop)
        }
    }

    @Test
    fun everyScreenInEveryTheme() {
        for (page in PAGES) {
            for (spec in AllThemes) for (ground in Ground.entries) shoot(page, "${spec.id.key}-${ground.name.lowercase()}", 390.dp, 844.dp, Breakpoint.Portrait, spec, ground)
        }
    }
}
