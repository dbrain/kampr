package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.ListView
import dev.kampr.shared.model.SessionBook
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.HerdLandscape
import dev.kampr.shared.ui.HerdListing
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.LocalFleet
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.LocalMosaic
import dev.kampr.shared.ui.ManageIo
import dev.kampr.shared.ui.MenuAnchor
import dev.kampr.shared.ui.News
import dev.kampr.shared.ui.SidePulls
import dev.kampr.shared.ui.sessionsOf
import dev.kampr.shared.util.isoOfUnix
import dev.kampr.shared.wire.ContainerInfo
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

private const val T = 1_766_491_200L
private const val M = 60L
private const val H = 3600L

private object ManagesAll : ManageIo {
    override val enabled = true
    override fun openNew(paneId: String?) = Unit
    override fun openActions(paneId: String) = Unit
    override fun openMenu(paneId: String, at: MenuAnchor?) = Unit
}

private var made = 0L

private fun pane(node: String, name: String, status: String, moved: Long, folder: String) = PaneInfo(
    id = "$node/${made++}",
    nodeId = node,
    workspace = "dev",
    workspaceId = "$node/w1",
    label = name,
    cwd = "/home/u/dev/$folder",
    agent = "claude",
    agentStatus = status,
    createdUnix = made,
    updatedAt = isoOfUnix(T - moved),
)

private val HERD = Herd(
    nodes = listOf(
        NodeInfo("A", "desk", kind = "local", online = true),
        NodeInfo("B", "workshop", online = true, containers = listOf(ContainerInfo("c1", "registry", state = "running"), ContainerInfo("c2", "postgres", state = "exited", exitCode = 1))),
        NodeInfo("C", "attic", online = true),
    ),
    panes = listOf(
        pane("B", "Render the tide charts", "working", 6 * M, "charts"),
        pane("A", "Async import", "blocked", 22 * M, "import"),
        pane("A", "Menus in the player", "working", 4 * M, "player"),
        pane("A", "Copy and the sidebar", "idle", 43 * M, "client"),
        pane("A", "Gallery against the old one", "idle", 3 * H, "gallery"),
        pane("A", "Recent episodes", "idle", 9 * H, "episodes"),
        pane("C", "Fail-open plan", "done", 26 * H, "plan"),
        pane("C", "Security report", "done", 10 * H, "policy"),
        pane("A", "Old branch", "idle", 80 * H, "old"),
        pane("C", "Older branch", "idle", 200 * H, "older"),
    ),
    known = true,
)

private val VISITED = listOf(5 * M, 20 * M, 30 * M, 0, 5 * H, 9 * H).mapIndexed { at, ago -> HERD.panes[at].id to T - ago }.toMap()

class HerdSectionsArtboardTest {
    private val out = File("build/artboards")

    private fun listing(view: ListView) = SessionBook(MemoryPrefs(), { HERD }) { T }.apply {
        moved(HERD)
        told(VISITED, emptyList())
        show(view)
    }.let { HerdListing(it.view, it.sections, it::heat, pulls = SidePulls(PULLS.copy(prs = PULLS.prs.mapIndexed { at, row -> if (at == 0) row.copy(panes = listOf("S/n:4")) else row }), CHECKED_OUT::sessionsOf) {}) }

    @Test
    fun everyLayoutInBothViews() {
        val live = ConnectionStatus.Live("full")
        val now = { T * 1000.0 }
        val news = News("Security report finished", AgentStatus.Done, 2, 1)
        for (view in ListView.entries) {
            for (ground in Ground.entries) {
                for ((layout, size) in mapOf("portrait" to (411.dp to 860.dp), "landscape" to (860.dp to 411.dp), "sidebar" to (296.dp to 800.dp), "rail" to (56.dp to 800.dp))) {
                    val scale = if (layout == "sidebar" || layout == "rail") TypeScale.Desk else TypeScale.Phone
                    val file = File(out, "sections-${view.key}-$layout-${ground.name.lowercase()}.png")
                    val _ = render(size.first, size.second, themeOf("soft"), scale, file, ground) {
                        CompositionLocalProvider(LocalManage provides ManagesAll, LocalMosaic provides {}, LocalFleet provides {}) {
                            Box(Modifier.size(size.first, size.second)) {
                                when (layout) {
                                    "portrait" -> HerdPortrait(HERD, live, now, { 4.0 }, {}, listing = listing(view), news = news)
                                    "landscape" -> HerdLandscape(HERD, live, now, { 4.0 }, {}, listing = listing(view), news = news)
                                    else -> HerdSidebar(HERD, live, now, { 4.0 }, HERD.panes[3].id, "desk", "full access", {}, {}, collapsed = layout == "rail", folds = Folds(), listing = listing(view), news = news)
                                }
                            }
                        }
                    }
                    assertTrue(file.length() > 0)
                }
            }
        }
    }
}
