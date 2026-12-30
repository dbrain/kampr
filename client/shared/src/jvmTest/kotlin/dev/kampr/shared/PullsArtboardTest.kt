package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SkikoComposeUiTest
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PullsBook
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPageWide
import dev.kampr.shared.ui.PullsActions
import dev.kampr.shared.ui.PullsRoute
import dev.kampr.shared.ui.PullsScreen
import dev.kampr.shared.ui.sessionsOf
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PullAccount
import dev.kampr.shared.wire.PullBot
import dev.kampr.shared.wire.PullNotify
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NOW = 1_798_597_119L
private const val DAY = 86_400L

private fun pull(repo: String, number: Long, title: String, group: String, why: String, who: String? = null, ago: Long = 3 * DAY) = PullRequest("https://github.com/$repo/pull/$number", "github.com", repo, number, title, login = "dbrain", state = "open", updated = NOW - ago, group = group, why = why, who = who, `when` = NOW - ago)

private val DISMISSED = pull("megaport/klaxon", 228, "PLAT-4003: feat(rules) decode OSPF state change traps", "needs", "dismissed", "SKKapalavai", 7 * DAY).copy(loud = true, checks = "pass")

internal val PULLS = Pulls(
    at = NOW - 200,
    prs = listOf(
        DISMISSED,
        pull("megaport/terraform-provider-megaport", 91, "Retry the port order when the API answers 503, and say which attempt it was on when it gives up", "needs", "asked", "SKKapalavai", 3_600).copy(others = 6, loud = true, checks = "pending"),
        pull("dbrain/kampr", 24, "Find searches what is on screen", "mine", "replied", "CpuID", 9_000).copy(loud = true, review = "changes", checks = "fail", bot = PullBot("copilot-pull-request-reviewer", NOW - DAY)),
        pull("dbrain/kampr", 22, "Tags on machines", "mine", "approved", "CpuID").copy(review = "approved"),
        pull("dbrain/muffit", 7, "Portable builds", "mine", "waiting").copy(state = "draft"),
        pull("iflix/app", 1204, "Drop the legacy player", "changed", "merged", "CpuID").copy(state = "merged"),
        pull("iflix/app", 1201, "Something a newer hub knows about", "queue", "enqueued"),
        pull("megaport/docs", 3, "Spelling", "team", "team", "SKKapalavai"),
        pull("iflix/app", 1190, "Bump ktor from 3.4.0 to 3.4.1", "bots", "asked", "dependabot"),
    ),
    more = mapOf("team" to 119),
    accounts = listOf(PullAccount("github.com", "dbrain", "A", blocked = listOf("megaport"), trouble = "the keyring token has expired")),
    notify = mapOf("megaport" to "named", "acme/noisy" to "muted"),
)

internal val CHECKED_OUT = Herd(
    nodes = listOf(NodeInfo("A", "comingclean"), NodeInfo("S", "claude-sandbox")),
    panes = listOf(PaneInfo(id = "S/n:4", nodeId = "S", label = "ospf traps"), PaneInfo(id = "A/n:1", nodeId = "A", label = "retries")),
)

@OptIn(ExperimentalTestApi::class)
class PullsArtboardTest {
    private val sent = mutableListOf<ClientMsg.Manage>()

    private fun told(pulls: Pulls = PULLS): PullsBook = PullsBook(MemoryPrefs(), { "A" }, { true }) { sent += it as ClientMsg.Manage }.apply {
        ask()
        acked(ServerMsg.Managed("prs.list", true, null, rid = sent.last().rid, pulls = pulls))
    }

    private fun screen(name: String, make: () -> PullsBook = ::told, readOnly: Boolean = false, pressed: MutableSet<String> = mutableSetOf(), act: SkikoComposeUiTest.() -> Unit = {}) {
        for (ground in Ground.entries) {
            for (frame in Frame.entries) {
                val book = make()
                val actions = PullsActions(
                    { pressed += "close" },
                    { pressed += "refresh" },
                    { pressed += "open ${it.number}" },
                    book::notify.takeIf { !readOnly },
                    onSession = { pressed += "session $it" },
                    sessions = CHECKED_OUT::sessionsOf,
                )
                val file = shoot("pulls-$name", frame, ground, act) {
                    CompositionLocalProvider(LocalPageWide provides (frame == Frame.Desktop)) { PullsScreen(book, mapOf("A" to "comingclean"), NOW * 1000.0, actions) }
                }
                assertTrue(file.length() > 0)
            }
        }
    }

    private fun SkikoComposeUiTest.count(said: String): Int = onAllNodes(hasContentDescription(said, substring = true).or(hasText(said, substring = true))).fetchSemanticsNodes().size

    @Test
    fun everySection() {
        val pressed = mutableSetOf<String>()
        screen("told", pressed = pressed) {
            assertEquals(1, count("Open megaport/klaxon#228, PLAT-4003"))
            assertEquals(0, count("Open megaport/docs#3"), "a folded section")
            assertEquals(1, count("Open iflix/app#1201"), "a group from a newer hub")
            assertEquals(1, count("megaport needs SSO on every machine logged in as dbrain"))
            assertEquals(1, count("dbrain on comingclean · the keyring token has expired"))
            assertEquals(1 to 1, count("run gh auth refresh there") to count("run gh auth login in a terminal on that machine"))
            tap("Open megaport/klaxon#228")
            tap("Ask GitHub again")
            tap("Close pull requests")
        }
        assertEquals(setOf("open 228", "refresh", "close"), pressed)
    }

    @Test
    fun aRowLeadsToTheSessionsThatHaveItCheckedOut() {
        val pressed = mutableSetOf<String>()
        val (first, second) = PULLS.prs
        screen("sessions", { told(PULLS.copy(prs = listOf(first.copy(panes = listOf("S/n:4")), second.copy(panes = listOf("S/n:4", "A/n:1", "A/gone")), PULLS.prs[2].copy(panes = listOf("A/gone"))))) }, pressed = pressed) {
            assertEquals(2, count("which has megaport/terraform-provider-megaport#91 checked out"), "several are a choice, and one that is gone is not one")
            assertEquals(3, count("Open the session"))
            tap("on claude-sandbox, which has megaport/klaxon#228")
            tap("on comingclean, which has megaport/terraform")
        }
        assertEquals(setOf("session S/n:4", "session A/n:1"), pressed)
    }

    @Test
    fun aFoldedSectionOpens() = screen("teams") {
        tap("Your teams, 120")
        assertEquals(1, count("Open megaport/docs#3"))
        assertEquals(1, count("119 more not shown here"))
    }

    @Test
    fun aRowsSettings() {
        screen("settings") {
            tap("More about megaport/klaxon#228")
            assertEquals(1, count("In force: Named, set for megaport."))
            tap("Muted for megaport/klaxon")
        }
        assertEquals<ManageOp>(ManageOp.PullsNotify("A", "megaport/klaxon", PullNotify.Muted), sent.last().request)
    }

    @Test
    fun whatIsMutedCanBeBroughtBack() {
        screen("muted", { told(PULLS.copy(prs = emptyList(), more = emptyMap())) }) {
            assertEquals(1, count("No pull requests to show"))
            tap("Unmute acme/noisy")
        }
        assertEquals<ManageOp>(ManageOp.PullsNotify("A", "acme/noisy", null), sent.last().request)
    }

    @Test
    fun aReadOnlyDeviceHasNoSettings() = screen("readonly", readOnly = true) {
        assertEquals(0, count("More about"))
        assertEquals(0, count("Unmute"))
    }

    @Test
    fun nobodyLoggedIn() = screen("no-accounts", { told(Pulls(at = NOW)) }) { assertEquals(1, count("Install gh on one of them, run gh auth login")) }

    @Test
    fun aRefusalStandsOverTheLastAnswer() = screen("refused", {
        told().apply {
            ask()
            acked(ServerMsg.Managed("prs.list", false, null, rid = sent.last().rid, message = "gh is off on this machine"))
        }
    }) {
        assertEquals(1, count("Not updated · gh is off on this machine"))
        assertEquals(1, count("Open megaport/klaxon#228"))
    }

    @Test
    fun aTabletAndAPhoneOnItsSide() {
        for ((name, width, height) in listOf(Triple("tablet", 800.dp, 1100.dp), Triple("landscape", 844.dp, 390.dp))) {
            val book = told()
            val file = File("build/artboards/modals/pulls-told-$name.png")
            val _ = render(width, height, themeOf("soft"), TypeScale.Phone, file) {
                CompositionLocalProvider(LocalConnectionStatus provides ConnectionStatus.Live("full")) {
                    PullsScreen(book, emptyMap(), NOW * 1000.0, PullsActions({}, {}, {}, book::notify))
                }
            }
            assertTrue(file.length() > 0)
        }
    }

    @Test
    fun openingARowLeavesForItsPageAndOnlyAnHttpsOne() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val opened = mutableListOf<String>()
        val browser = object : UriHandler {
            override fun openUri(uri: String) {
                opened += uri
            }
        }
        val prefs = MemoryPrefs().apply { set("pulls.told", """{"node":"A","pulls":${Wire.json.encodeToString(PULLS.copy(prs = listOf(DISMISSED, DISMISSED.copy(url = "http://github.com/x", number = 9))))}}""") }
        val app = AppState(scope, KamprStore(), prefs, null, NoPush())
        app.store.accept(Wire.decode("""{"t":"hello","protocol":1,"node_id":"A","role":"full","caps":{"manage":true,"prs.list":true}}""")!!)
        shoot("pulls-route", Frame.Portrait, act = {
            assertEquals(0, count("Open megaport/klaxon#9"))
            tap("Open megaport/klaxon#228")
        }) {
            Box(Modifier.fillMaxSize()) {
                CompositionLocalProvider(LocalUriHandler provides browser) { PullsRoute(app, Herd(listOf(NodeInfo("A", "comingclean")), known = true), NOW * 1000.0) }
            }
        }
        assertEquals(listOf(DISMISSED.url), opened)
        assertEquals(listOf(false, true), app.pulls.pulls?.prs?.map { it.loud })
        scope.cancel()
    }
}
