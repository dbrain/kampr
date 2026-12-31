package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.capsFor
import dev.kampr.shared.model.hasDesk
import dev.kampr.shared.model.moved
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.net.anchorPane
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ResumeRecord

// Root-window coordinates for the corner a context menu hangs off, which is the pointer's own cell
// on a desk (#426) and the "…" glyph's own box when a finger asked. Null on a phone, where the menu
// is a bottom sheet and there is no pointer to anchor to.
data class MenuAnchor(val x: Dp, val y: Dp)

// `caps.manage` false, or a read-only device, means the affordance is absent rather than
// present-and-failing — so every entry point asks this before it draws anything.
interface ManageIo {
    val enabled: Boolean

    // The pane's actions hold what only looks too, so a device that may change nothing still opens them.
    val looks: Boolean get() = true
    fun openNew(paneId: String?)

    // The in-session sheet: the pane, its tab and its workspace, and the things that only mean
    // something while you are looking at the pane.
    fun openActions(paneId: String)

    // The list menu, on a surface where the pane is a row rather than a screen. Defaulted onto
    // `openActions` because `ManageIo` is implemented by test doubles in four modules and two of
    // them are not this one's to edit; `AppManage` is the only implementor that answers it.
    fun openMenu(paneId: String, at: MenuAnchor? = null) = openActions(paneId)

    // The + beside one machine: a Kampr session on that host, with nothing to fill in. There is no
    // sheet in front of it, so the ack and the refusal are both `AppState`'s to catch.
    fun quickSession(nodeId: String) = Unit

    // A machine's folder, from beside its +. The node answers a path only for a device that may
    // type, so a read-only one is not offered a folder it would only be refused.
    val browses: Boolean get() = false
    fun browse(node: NodeInfo) = Unit

    // A container's detail sheet (docs/19).
    fun openContainer(nodeId: String, containerId: String) = Unit

    // The + beside a running container: a shell in it, opened the way the host's + opens a session.
    fun containerShell(nodeId: String, containerId: String) = Unit

    // docs/28: Kampr's MCP server put into Claude on one machine. A full device's alone.
    val installsMcp: Boolean get() = false
    fun installMcp(nodeId: String) = Unit

    // docs/38: what this herd does about one machine, session, container or pull request.
    val automates: Boolean get() = false
    fun automate(key: String) = Unit

    // The whole New sheet, aimed at one machine.
    fun newOn(nodeId: String) = Unit

    // Whether a machine can step `by` places, and the step itself.
    fun movesMachine(nodeId: String, by: Int): Boolean = false
    fun moveMachine(nodeId: String, by: Int) = Unit
    val tagsMachines: Boolean get() = false
    fun tagMachine(nodeId: String, tags: List<String>) = Unit

    // docs/25: what a boot left on a machine that a person may run again, or drop unrun.
    fun resumable(nodeId: String): List<ResumeRecord> = emptyList()
    fun resume(nodeId: String, record: ResumeRecord) = Unit
    fun resumeAll(nodeId: String) = Unit
    fun dismissResume(nodeId: String, record: ResumeRecord) = Unit
}

object NoManage : ManageIo {
    override val enabled: Boolean get() = false
    override val looks: Boolean get() = false
    override fun openNew(paneId: String?) = Unit
    override fun openActions(paneId: String) = Unit
    override fun openMenu(paneId: String, at: MenuAnchor?) = Unit
    override fun quickSession(nodeId: String) = Unit
}

val LocalManage: ProvidableCompositionLocal<ManageIo> = staticCompositionLocalOf { NoManage }

class AppManage(private val state: AppState) : ManageIo {
    override val enabled: Boolean get() = state.store.canManage
    override val browses: Boolean get() = !state.store.readOnly
    override fun browse(node: NodeInfo) = state.open(FilesPlace.Dir(node.id, anchorPane(node.id), "~"))
    override fun openNew(paneId: String?) {
        val node = paneId?.let { state.store.paneInfo(it)?.nodeId }
            ?: state.store.herd.value.nodes.firstOrNull { it.kind == "local" }?.id
            ?: state.store.herd.value.orderedNodes().firstOrNull()?.id
            ?: return
        state.openSheet(Sheet.New(node, paneId))
    }

    override fun openActions(paneId: String) {
        state.openSheet(Sheet.Actions(paneId))
    }

    override fun openMenu(paneId: String, at: MenuAnchor?) {
        state.openSheet(Sheet.Menu(paneId, at))
    }

    override fun quickSession(nodeId: String) {
        state.quickSession(nodeId)
    }

    override fun openContainer(nodeId: String, containerId: String) {
        state.openContainer(nodeId, containerId)
    }

    override fun containerShell(nodeId: String, containerId: String) {
        state.containerShell(nodeId, containerId)
    }

    override val installsMcp: Boolean get() = enabled && state.store.decides

    override fun installMcp(nodeId: String) = state.installMcp(nodeId)

    override val automates: Boolean get() = state.automates

    override fun automate(key: String) = state.automate(key)

    override fun newOn(nodeId: String) {
        state.openSheet(Sheet.New(nodeId, null))
    }

    private fun orderAfter(nodeId: String, by: Int): List<String>? {
        if (!enabled || state.store.hello.value?.caps?.herdOrder != true) return null
        return state.store.herd.value.moved(nodeId, by)
    }

    override fun movesMachine(nodeId: String, by: Int): Boolean = orderAfter(nodeId, by) != null

    override fun moveMachine(nodeId: String, by: Int) {
        orderAfter(nodeId, by)?.let { state.manage(ManageOp.HerdOrder(it)) }
    }

    override val tagsMachines: Boolean get() = enabled && state.store.hello.value?.caps?.herdTags == true

    override fun tagMachine(nodeId: String, tags: List<String>) {
        if (tagsMachines) state.manage(ManageOp.HerdTags(nodeId, tags))
    }

    override fun resumable(nodeId: String): List<ResumeRecord> = state.resumes.on(nodeId)

    override fun resume(nodeId: String, record: ResumeRecord) = state.resumes.resume(nodeId, record)

    override fun resumeAll(nodeId: String) = state.resumes.resumeAll(nodeId)

    override fun dismissResume(nodeId: String, record: ResumeRecord) = state.resumes.dismiss(nodeId, record)
}

@Composable
fun NewAction(paneId: String? = null, target: Dp = TOUCH, modifier: Modifier = Modifier) {
    val manage = LocalManage.current
    if (!manage.enabled) return
    GlyphAction(
        KamprIcons.plus,
        if (paneId == null) "Start a new workspace or session" else "Start something new from this pane",
        if (joined()) Kampr.tokens.color.onAccent else Kampr.tokens.color.accent,
        target,
        modifier,
        ground = if (joined()) Kampr.tokens.color.accent else Kampr.tokens.color.raise,
    ) { manage.openNew(paneId) }
}

// The host's own +, beside the machine it makes something on. The bar's + opens the sheet — the
// machine picker, the label, the directory, the variables, the worktrees, the named sessions — and
// that is the right screen for all of those and the wrong one for "a terminal on that box", which
// is the thing asked for most and the thing with nothing in it to decide.
//
// Asked of `isReachable` rather than of `online`: a Kampr session needs only the node, so the host
// this is most use on is the one whose herdr is cold.
@Composable
fun QuickSessionAction(node: NodeInfo, target: Dp = TOUCH, modifier: Modifier = Modifier, width: Dp = target) {
    val manage = LocalManage.current
    if (!manage.enabled || !node.isReachable) return
    GlyphAction(
        KamprIcons.plus,
        if (node.native == true) "New Kampr session on ${node.name}" else "New workspace on ${node.name}",
        Kampr.tokens.color.accent,
        target,
        modifier,
        chip = 22.dp,
        width = width,
        ground = if (joined()) Kampr.tokens.color.surface else Kampr.tokens.color.raise,
    ) { manage.quickSession(node.id) }
}

@Composable
fun PaneManageAction(paneId: String, target: Dp = TOUCH, modifier: Modifier = Modifier) {
    val manage = LocalManage.current
    if (!manage.enabled) return
    GlyphAction(KamprIcons.ellipsis, "Show pane actions", Kampr.tokens.color.dim, target, modifier) {
        manage.openActions(paneId)
    }
}

@Composable
fun ManageLayer(state: AppState, herd: Herd, breakpoint: Breakpoint, surfaces: PaneSurfaces = FallbackSurfaces) {
    val outcome by state.store.managed.collectAsState()
    val caps by state.store.nodeCaps.collectAsState()
    // A sheet already up when the role moved is a write affordance like any other. `openSheet`
    // refuses all but the pane's actions for a read-only device; a demotion has to reach the one
    // already open.
    val manages = state.store.canManage
    if (!manages) LaunchedEffect(Unit) { state.closeSheet() }
    // Not a `Sheet`: the find bar is opened *from* the actions sheet, which closes on the way, and
    // a second entry in that enum would make "which sheet is up" answerable two ways.
    state.findingOn?.let { paneId ->
        val found by state.store.found.collectAsState()
        val history = state.store.pane(paneId).scrollback
        // A match is counted from the live row, and a pane still printing moves that row away from it.
        val searchedAt = remember(found) { history.fromTop + history.historyRows }
        FindSheet(
            paneId = paneId,
            subject = herd.panes.firstOrNull { it.id == paneId }?.let(::paneTitle) ?: paneId.substringAfter('/'),
            breakpoint = breakpoint,
            found = found,
            onSearch = { state.find(paneId, it) },
            onDismiss = state::closeFind,
            initial = state.findQuery,
            pick = { hit ->
                val moved = (history.fromTop + history.historyRows - searchedAt).coerceAtLeast(0)
                val now = hit.copy(fromBottom = hit.fromBottom + moved, endFromBottom = hit.endFromBottom + moved)
                val held = history.historyRows + state.store.pane(paneId).cells.rows
                { state.showFound(paneId, now) }.takeIf { surfaces.terminalShown(paneId) && now.fromBottom < held }
            },
        )
    }
    when (val sheet = state.sheet?.takeIf { manages || it is Sheet.Actions }) {
        null -> Unit

        is Sheet.New -> {
            val node = herd.nodes.firstOrNull { it.id == sheet.nodeId } ?: return
            NewSheet(
                breakpoint = breakpoint,
                node = node,
                pane = sheet.paneId?.let { id -> herd.panes.firstOrNull { it.id == id } },
                nodes = herd.orderedNodes(),
                caps = capsFor(node.id, caps, herd),
                outcome = outcome,
                onManage = state::manage,
                // A pane belongs to exactly one machine, so aiming the sheet somewhere else is
                // also letting go of the pane it was opened from.
                onNode = { state.openSheet(Sheet.New(it, null)) },
                onNodePicker = { state.go(Screen.Setup) },
                onDismiss = state::closeSheet,
                onCreated = state::opening,
                onSplit = if (LocalMosaic.current != null) state::openingSplit else null,
                panes = herd.panes,
                // `askCaps` keeps a ten-second floor under the connection's own polling, which is
                // right for a herd patch and wrong for the one moment the operator has just
                // changed the answer. This asks past it.
                onRefreshCaps = { state.connection.send(ClientMsg.RequestCaps) },
                agentArgs = state.agentArgs,
                // `hello.caps` speaks for the node this device is connected to and no other.
                muffit = node.muffit ?: (state.store.hello.value?.let { it.caps.muffit && it.nodeId == node.id } == true),
                onAsk = { op, rid -> state.connection.send(ClientMsg.Manage(op, rid)) },
            )
        }

        is Sheet.Actions -> {
            val pane = herd.panes.firstOrNull { it.id == sheet.paneId } ?: return
            val repo = rememberRepoHead(pane.id, pane.cwd)
            PaneActionsSheet(
                breakpoint = breakpoint,
                pane = pane,
                outcome = outcome,
                onManage = state::manage,
                onDismiss = state::closeSheet,
                panes = herd.panes,
                // Absent rather than present-and-failing, the same rule the passkey button follows. Over
                // a conversation alone the search is the transcript's own, which `tools` offers.
                onFind = { state.openFind(pane.id) }
                    .takeIf { state.store.hello.value?.caps?.find == true && surfaces.terminalShown(pane.id) },
                onFiles = { state.open(FilesPlace.Dir(pane.nodeId, pane.id, pane.cwd ?: "~")) }
                    .takeIf { !state.store.readOnly },
                onReview = repo?.let { { state.open(FilesPlace.Repo(pane.nodeId, pane.id, it.root)) } },
                tools = { surfaces.Tools(pane.id, state::closeSheet) },
                desk = herd.hasDesk(pane.nodeId),
                headless = herd.nodes.firstOrNull { it.id == pane.nodeId }?.claude == true,
                ops = herd.nodes.firstOrNull { it.id == pane.nodeId }?.ops.orEmpty(),
                onCreated = state::opening,
                onAsk = { op, rid -> state.connection.send(ClientMsg.Manage(op, rid)) },
                start = sheet.start,
                onAutomate = { state.automate(pane.id) }.takeIf { state.automates },
                manages = manages,
            )
        }

        is Sheet.Menu -> {
            val pane = herd.panes.firstOrNull { it.id == sheet.paneId } ?: return
            PaneMenu(
                breakpoint = breakpoint,
                pane = pane,
                anchor = sheet.at,
                outcome = outcome,
                onManage = state::manage,
                onOpen = { state.openPane(pane.id) },
                onDismiss = state::closeSheet,
                desk = herd.hasDesk(pane.nodeId),
                tags = herd.nodes.any { it.id == pane.nodeId && ManageOp.PaneTags.OP in it.ops },
                onAutomate = { state.automate(pane.id) }.takeIf { state.automates },
            )
        }

        is Sheet.Container -> {
            val container = herd.nodes.firstOrNull { it.id == sheet.nodeId }?.containers?.firstOrNull { it.id == sheet.containerId }
            // Removed, or its machine gone: the poll would only be refused from here on.
            LaunchedEffect(container == null) { if (container == null) state.closeSheet() }
            val node = herd.nodes.firstOrNull { it.id == sheet.nodeId } ?: return
            container ?: return
            DockerSheet(
                breakpoint = breakpoint,
                node = node,
                container = container,
                detail = state.containers.detail,
                refusal = state.containers.refusal,
                now = wallClockMillis() + state.clockOffsetMs,
                onManage = state.containers::act,
                onDismiss = state::closeSheet,
                onAutomate = { state.automate("${node.id}/docker:${container.name}") }.takeIf { state.automates },
            )
        }
    }
}

private fun Herd.hasDesk(nodeId: String): Boolean = nodes.firstOrNull { it.id == nodeId }?.hasDesk == true
