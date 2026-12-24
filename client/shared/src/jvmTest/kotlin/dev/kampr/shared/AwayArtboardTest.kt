package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SkikoComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AwayBook
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.ui.AwayActions
import dev.kampr.shared.ui.AwayOffer
import dev.kampr.shared.ui.AwayScreen
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.LocalAwayOffer
import dev.kampr.shared.wire.AwayAgent
import dev.kampr.shared.wire.AwayFile
import dev.kampr.shared.wire.AwayLink
import dev.kampr.shared.wire.AwayRepo
import dev.kampr.shared.wire.AwaySummary
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NOW = 1_766_491_200L

private fun pane(id: String, label: String) = PaneInfo(id = id, nodeId = id.substringBefore('/'), label = label, agent = "claude", agentStatus = "idle", updatedAt = "2025-12-23T11:50:00Z")

private val HERD = Herd(
    nodes = listOf(
        NodeInfo("A", "comingclean", online = true, ops = listOf("away.digest", "away.summary")),
        NodeInfo("B", "threnody", online = true, ops = listOf("away.digest")),
        NodeInfo("D", "attic", online = true),
    ),
    panes = listOf(pane("A/1", "Fix tide tables"), pane("A/2", "harbour map"), pane("A/3", "release"), pane("B/1", "chart import"), pane("D/1", "loft")),
    known = true,
)

private val TOLD = mapOf(
    "A" to listOf(
        AwayAgent(
            "A/1", "claude", "finished",
            asked = "the tide tables are blank offline, can you sort it and push", asks = 3,
            did = "The tide tables now load offline and it's pushed. They were blank because the cache was keyed by the full address, query string included.",
            files = listOf(AwayFile("crates/tides/src/cache/store.rs", 120, 34), AwayFile("web/src/routes/tides/+page.svelte", 18, 2)),
            changed = 2, workers = 1, links = listOf(AwayLink("https://github.com/a/b/pull/412", true)), ended = NOW - 900, busy = 3_900,
            repo = AwayRepo("/srv/tides", "main", listOf("Tide tables load offline", "The cache is keyed by station"), 2, 0),
        ),
        AwayAgent(
            "A/2", "claude", "asking", question = "Bash: rm -rf build/ && make tiles", asked = "make the map draw once instead of twice", asks = 1,
            did = "Found it: the map draws again whenever a label wraps.", ended = NOW - 3_000, busy = 700,
        ),
        AwayAgent(
            "A/3", "claude", "finished", asked = "cut the release", asks = 1, did = "0.4.1 is out.", ended = NOW - 5_000, busy = 1_260,
            repo = AwayRepo("/srv/tides", "main", emptyList(), 2, 0),
            summary = AwaySummary("It released 0.4.1 after fixing one failing map test. The Android build is still waiting for its signing key, which only you can add.", "claude-haiku-5-5", 0.0021, 1_840, 62),
        ),
    ),
    "B" to listOf(AwayAgent("B/1", "muffit", "stuck", trouble = "Rate limited until 14:00", asked = "import the 2024 charts", asks = 1, ended = NOW - 6_000, busy = 240)),
)

@OptIn(ExperimentalTestApi::class)
class AwayArtboardTest {
    private val sent = mutableListOf<ClientMsg.Manage>()

    private fun book() = AwayBook(MemoryPrefs(), { HERD }) { sent += it as ClientMsg.Manage }.apply {
        look((NOW - 11_000) * 1000.0)
        look(NOW * 1000.0)
    }

    private fun told(): AwayBook = book().apply {
        sent.clear()
        open(NOW * 1000.0)
        for (ask in sent.toList()) acked(ServerMsg.Managed("away.digest", true, null, rid = ask.rid, agents = TOLD.getValue(ask.rid!!.substringAfterLast(':'))))
    }

    private fun screen(name: String, make: () -> AwayBook, pressed: MutableList<String> = mutableListOf(), act: SkikoComposeUiTest.() -> Unit = {}) {
        for (ground in Ground.entries) {
            for (frame in listOf(Frame.Portrait, Frame.Desktop)) {
                val book = make()
                val actions = AwayActions({}, { pressed += "open ${it.pane}" }, { it, root -> pressed += "diff ${it.pane} $root" }, book::summarise)
                val file = shoot("away-$name", frame, ground, act) { AwayScreen(book, HERD, NOW * 1000.0, actions) }
                assertTrue(file.length() > 0)
            }
        }
    }

    @Test
    fun everyAgent() = screen("told", ::told)

    @Test
    fun oneOpenedOut() {
        val pressed = mutableListOf<String>()
        screen("files", ::told, pressed) {
            tap("Show the files, 2 files")
            tap("What changed in Fix tide tables")
            tap("Open Fix tide tables")
        }
        assertEquals(setOf("diff A/1 /srv/tides", "open A/1"), pressed.toSet())
    }

    @Test
    fun aSummaryBeingAskedFor() {
        screen("asking", ::told) { tap("Summarise harbour map") }
        assertEquals("away.summary", sent.last().request.op)
    }

    @Test
    fun nothingToldYet() = screen("waiting", { book().apply { open(NOW * 1000.0) } })

    @Test
    fun theOfferAboveTheHerd() {
        val now = NOW * 1000.0
        val live = ConnectionStatus.Live("full")
        for (frame in listOf(Frame.Portrait, Frame.Desktop)) {
            var opened = 0
            val _ = shoot("away-offer", frame, act = { tap("While you were away, 5 agents have news") }) {
                CompositionLocalProvider(LocalAwayOffer provides AwayOffer(book()) { opened++ }) {
                    if (frame == Frame.Portrait) {
                        HerdPortrait(HERD, live, { now }, { 12.0 }, emptyList(), {}, null)
                    } else {
                        Box(Modifier.size(296.dp, 800.dp)) {
                            HerdSidebar(HERD, live, { now }, { 12.0 }, emptyList(), null, "desk", "full access", {}, {})
                        }
                    }
                }
            }
            assertEquals(1, opened)
        }
    }
}
