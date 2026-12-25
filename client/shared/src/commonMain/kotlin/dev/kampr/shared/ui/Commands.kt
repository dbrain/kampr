package dev.kampr.shared.ui

import dev.kampr.shared.model.ListView
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.isNative
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.paints
import dev.kampr.shared.model.tabOf
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.SplitDirection
import dev.kampr.shared.wire.ZoomMode
import dev.kampr.shared.wire.hasTerminal
import dev.kampr.shared.wire.isMuffit
import dev.kampr.shared.wire.talks

enum class CommandGroup(val title: String) {
    Go("Go to"),
    Panes("Panes"),
    Make("Start something"),
    View("View"),
    Mosaic("Mosaic"),
    Agent("Agent"),
    App("App"),
}

// `act` answers what pressing it would do right now, or null where there is nothing to do: that is
// what decides whether the palette lists it and whether its chord is taken from whatever has the
// keyboard.
class Command(
    val id: String,
    val title: String,
    val group: CommandGroup,
    chord: String? = null,
    val words: String = "",
    // In the palette already as a place, or the palette itself.
    val listed: Boolean = true,
    // Runs again for as long as its chord is held.
    val steps: Boolean = false,
    val act: CommandDeck.() -> (() -> Unit)?,
) {
    val default: Chord? = chord?.let { parseChord(it) ?: error("$id has no such chord as $it") }
}

private fun CommandDeck.palette(prefill: String): () -> Unit = { palette = if (palette == null) prefill else null }

private fun CommandDeck.go(screen: Screen): (() -> Unit)? = app?.let { { it.go(screen) } }

// The order on screen, so a step never lands somewhere the list does not show next.
private fun AppState.listed(): List<PaneInfo> {
    val herd = store.herd.value
    if (sessions.view == ListView.Machines) return herd.groups().flatMap { it.panes }
    val panes = herd.panes.associateBy { it.id }
    val shown = sessions.sections.let { it.regulars + it.moved + if (sessions.quietOpen) it.quiet else emptyList() }
    return shown.mapNotNull(panes::get)
}

private fun <T> List<T>.step(at: Int, by: Int): T? = if (isEmpty()) null else this[if (at < 0) (if (by > 0) 0 else lastIndex) else (at + by).mod(size)]

private fun CommandDeck.hand(): PaneInfo? = app?.let { it.store.herd.value.panes.firstOrNull { pane -> pane.id == it.paneInHand } }

private fun CommandDeck.node(): NodeInfo? = app?.store?.herd?.value?.let { herd ->
    val nodes = herd.orderedNodes()
    val at = hand()?.nodeId
    nodes.firstOrNull { it.id == at } ?: nodes.firstOrNull { it.kind == "local" } ?: nodes.firstOrNull()
}

private fun CommandDeck.stepPane(by: Int): (() -> Unit)? {
    val app = app ?: return null
    val panes = app.listed()
    val next = panes.step(panes.indexOfFirst { it.id == app.paneInHand }, by)?.takeIf { it.id != app.paneInHand } ?: return null
    return { app.openPane(next.id) }
}

private fun CommandDeck.stepMachine(by: Int): (() -> Unit)? {
    val app = app ?: return null
    val machines = app.store.herd.value.groups().filter { it.panes.isNotEmpty() }
    val here = hand()?.nodeId
    val next = machines.step(machines.indexOfFirst { it.node.id == here }, by)?.takeIf { it.node.id != here } ?: return null
    return { app.openPane(next.panes.first().id) }
}

private fun CommandDeck.needsYou(): (() -> Unit)? {
    val app = app ?: return null
    val waiting = app.triage().map { it.pane.id }
    val next = waiting.step(waiting.indexOf(app.paneInHand), 1)?.takeIf { it != app.paneInHand } ?: return null
    return { app.openPane(next) }
}

private fun CommandDeck.toggleView(): (() -> Unit)? {
    val app = app ?: return null
    val screen = app.screen as? Screen.Pane ?: return null
    if (!app.store.paneInfo(screen.paneId).let { it.talks && it.paints }) return null
    return { app.setPaneView(if (screen.view == PaneView.Conversation) PaneView.Terminal else PaneView.Conversation) }
}

// A mosaic cell opened as the whole window is put back among the others by the same press.
private fun CommandDeck.zoomCell(): (() -> Unit)? {
    val app = app ?: return null
    val screen = app.screen
    if (screen is Screen.Pane && screen.from == Screen.Mosaic) return app::back
    return app.mosaicFocus?.let { { app.openPane(it) } }
}

private fun CommandDeck.managed(): AppState? = app?.takeIf { it.store.canManage }

private fun CommandDeck.moveMachine(by: Int): (() -> Unit)? {
    val manage = managed()?.let(::AppManage) ?: return null
    val node = node()?.takeIf { manage.movesMachine(it.id, by) } ?: return null
    return { manage.moveMachine(node.id, by) }
}

private fun CommandDeck.actions(start: ActionStart?, fits: (PaneInfo) -> Boolean = { true }): (() -> Unit)? {
    val app = managed() ?: return null
    val pane = hand()?.takeIf(fits) ?: return null
    return { app.openSheet(Sheet.Actions(pane.id, start)) }
}

private fun CommandDeck.split(direction: SplitDirection): (() -> Unit)? {
    val app = managed() ?: return null
    val pane = hand()?.takeIf { it.hasTerminal } ?: return null
    return { app.splitPane(pane.id, direction, mosaic) }
}

private fun CommandDeck.clear(): (() -> Unit)? {
    val app = managed() ?: return null
    val pane = hand()?.takeIf { pane -> pane.clears(node()?.ops.orEmpty()) } ?: return null
    return { app.clearPane(pane.id) }
}

private fun CommandDeck.find(): (() -> Unit)? {
    hooks["pane.find"]?.let { return it }
    val app = managed()?.takeIf { it.store.hello.value?.caps?.find == true } ?: return null
    val pane = hand()?.takeIf { it.hasTerminal } ?: return null
    return { app.openFind(pane.id) }
}

private fun CommandDeck.files(): (() -> Unit)? {
    val app = app?.takeIf { !it.store.readOnly } ?: return null
    val pane = hand() ?: return null
    return { app.open(FilesPlace.Dir(pane.nodeId, pane.id, pane.cwd ?: "~")) }
}

private fun CommandDeck.fill(): (() -> Unit)? {
    val app = managed() ?: return null
    val pane = hand()?.takeIf { it.hasTerminal && !it.isNative && !it.isMuffit } ?: return null
    return { app.manage(ManageOp.PaneZoom(pane.id, ZoomMode.Toggle)) }
}

private fun CommandDeck.sideBySide(): (() -> Unit)? {
    val app = app?.takeIf { mosaic && !it.compact } ?: return null
    val pane = (app.screen as? Screen.Pane)?.paneId?.takeIf { app.store.herd.value.tabOf(it).size > 1 } ?: return null
    return { app.openTab(pane) }
}

private fun CommandDeck.sidebar(): (() -> Unit)? = app?.takeIf { !it.compact && it.screen != Screen.Mosaic }?.let { { it.collapseSidebar(!it.sidebarCollapsed) } }

const val GO_TO_ANYTHING = "go.anything"

val COMMANDS: List<Command> = listOf(
    Command(GO_TO_ANYTHING, "Go to anything", CommandGroup.Go, "mod+k", listed = false) { palette("") },
    Command("go.command", "Run a command", CommandGroup.Go, "mod+shift+;", listed = false) { palette(COMMAND_PREFIX) },
    Command("go.herd", "Herd", CommandGroup.Go, words = "list panes") { go(Screen.Herd) },
    Command("go.fleet", "Fleet", CommandGroup.Go, listed = false) { go(Screen.Fleet) },
    Command("pane.next", "Next pane", CommandGroup.Panes, "mod+shift+.", steps = true) { hooks["pane.next"] ?: stepPane(1) },
    Command("pane.previous", "Previous pane", CommandGroup.Panes, "mod+shift+,", steps = true) { hooks["pane.previous"] ?: stepPane(-1) },
    Command("pane.needs-you", "Next pane that needs you", CommandGroup.Panes, "mod+shift+a", "blocked finished triage attention") { needsYou() },
    Command("pane.last", "Last pane", CommandGroup.Panes, "mod+shift+l", "back previous") {
        app?.let { app -> app.lastPane?.takeIf { id -> app.store.herd.value.panes.any { it.id == id } }?.let { { app.openPane(it) } } }
    },
    Command("machine.next", "Next machine", CommandGroup.Panes, words = "host node", steps = true) { stepMachine(1) },
    Command("machine.previous", "Previous machine", CommandGroup.Panes, words = "host node", steps = true) { stepMachine(-1) },
    Command("machine.up", "Move machine up", CommandGroup.Panes, words = "host node order") { moveMachine(-1) },
    Command("machine.down", "Move machine down", CommandGroup.Panes, words = "host node order") { moveMachine(1) },
    Command("pane.actions", "Pane actions", CommandGroup.Panes, words = "menu") { actions(null) },
    Command("pane.rename", "Rename pane", CommandGroup.Panes, words = "label name session") { actions(ActionStart.Rename) { it.hasTerminal } },
    Command("pane.clear", "Clear pane", CommandGroup.Panes, words = "screen scrollback") { clear() },
    Command("pane.close", "Close pane", CommandGroup.Panes, "mod+shift+x", "end session kill") { actions(ActionStart.Close) },
    Command("pane.split-right", "Split right", CommandGroup.Panes, "mod+shift+\\") { split(SplitDirection.Right) },
    Command("pane.split-down", "Split down", CommandGroup.Panes, "mod+shift+d") { split(SplitDirection.Down) },
    Command("pane.fill", "Fill the tab", CommandGroup.Panes, words = "zoom desk herdr") { fill() },
    Command("pane.find", "Find in pane", CommandGroup.Panes, "mod+shift+f", "search scrollback transcript") { find() },
    Command("pane.files", "Browse files", CommandGroup.Panes, words = "folder directory git") { files() },
    Command("session.new", "New session on this machine", CommandGroup.Make, "mod+shift+s", "shell terminal kampr") {
        managed()?.let { app -> node()?.takeIf { it.isReachable }?.let { { app.quickSession(it.id) } } }
    },
    Command("new.sheet", "New…", CommandGroup.Make, "mod+shift+o", "workspace tab agent worktree create") {
        managed()?.let { app -> node()?.let { { AppManage(app).openNew(app.paneInHand) } } }
    },
    Command("view.toggle", "Switch terminal and conversation", CommandGroup.View, "mod+shift+y", "toggle") { toggleView() },
    Command("view.sidebar", "Show or hide the sidebar", CommandGroup.View, "mod+shift+b", "toggle collapse rail") { sidebar() },
    Command("mosaic.open", "Mosaic", CommandGroup.Mosaic, "mod+shift+g", listed = false) { if (mosaic) go(Screen.Mosaic) else null },
    Command("mosaic.side-by-side", "Show this tab side by side", CommandGroup.Mosaic, words = "split tiles") { sideBySide() },
    Command("mosaic.zoom", "Zoom the mosaic cell, or put it back", CommandGroup.Mosaic, "mod+shift+m", "fill unzoom") { zoomCell() },
    Command("mosaic.left", "Focus the cell to the left", CommandGroup.Mosaic) { hooks["mosaic.left"] },
    Command("mosaic.right", "Focus the cell to the right", CommandGroup.Mosaic) { hooks["mosaic.right"] },
    Command("mosaic.up", "Focus the cell above", CommandGroup.Mosaic) { hooks["mosaic.up"] },
    Command("mosaic.down", "Focus the cell below", CommandGroup.Mosaic) { hooks["mosaic.down"] },
    Command("mosaic.add", "Add a pane to the mosaic", CommandGroup.Mosaic) { hooks["mosaic.add"] },
    Command("mosaic.remove", "Remove this cell from the mosaic", CommandGroup.Mosaic) { hooks["mosaic.remove"] },
    Command("mosaic.save", "Save the mosaic layout", CommandGroup.Mosaic) { hooks["mosaic.save"] },
    Command("reply.focus", "Write a reply", CommandGroup.Agent, "mod+shift+'", "focus reply box composer") { hooks["reply.focus"] },
    Command("agent.stop", "Stop the agent", CommandGroup.Agent, words = "interrupt turn") { hooks["agent.stop"] },
    Command("app.settings", "Settings", CommandGroup.App, listed = false) { go(Screen.Setup) },
    Command("app.keyboard", "Change the keys", CommandGroup.App, words = "keyboard shortcuts rebind chords") { if (keyboard) go(Screen.Keyboard) else null },
    Command("app.keys", "Keyboard help", CommandGroup.App, "mod+/", "shortcuts bindings") { if (keyboard) ({ help = !help }) else null },
)

private val BY_ID = COMMANDS.associateBy { it.id }

fun commandOf(id: String): Command? = BY_ID[id]
