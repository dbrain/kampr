package dev.kampr.shared.ui

import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.Filter
import dev.kampr.shared.model.FilterTerm
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.TermKind
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.homeRelative
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.parseTerms
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.net.anchorPane
import dev.kampr.shared.wire.ContainerInfo
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo

sealed interface PaletteTarget {
    data class OpenPane(val paneId: String) : PaletteTarget
    data class Go(val screen: Screen) : PaletteTarget
    data class NewOn(val nodeId: String) : PaletteTarget
    data class Files(val place: FilesPlace) : PaletteTarget
    data class Container(val nodeId: String, val containerId: String) : PaletteTarget
    data class Run(val command: Command) : PaletteTarget

    // docs/30: a filter term typed into the palette, kept until cleared or for good.
    data class Focus(val terms: List<FilterTerm>) : PaletteTarget
    data class Stand(val terms: List<FilterTerm>) : PaletteTarget

    // What a machine found, opened at the line, the turn or the file, looking for what was typed.
    data class Hit(val row: SearchRow, val query: String) : PaletteTarget
}

data class PaletteField(val text: String, val weight: Int)

data class PaletteItem(
    val title: String,
    val detail: String,
    val target: PaletteTarget,
    val fields: List<PaletteField>,
    val status: AgentStatus? = null,
    val chord: String? = null,
    // Listed because the palette shows everything, though a filter keeps it off the list.
    val hidden: Boolean = false,
)

// Nine, because a result is picked by its digit and there is no tenth digit to press.
const val PALETTE_SHOWN = 9

fun paletteItems(herd: Herd, mosaic: Boolean, canCreate: Boolean, canBrowse: Boolean, filter: Filter = Filter(), pulls: Boolean = false, autos: Boolean = false): List<PaletteItem> {
    val nodes = herd.orderedNodes()
    val names = nodes.associate { it.id to it.name }
    val listed = herd.groups().flatMap { it.panes }
    val fleet = herd.panes.filter { it.fleet != null }
    val shown = herd.filtered(filter, emptyList())
    val shownPanes = shown.panes.mapTo(HashSet()) { it.id }
    val shownContainers = shown.nodes.flatMapTo(HashSet()) { node -> node.containers.map { node.id to it.id } }
    val panes = (listed + fleet).map { paneItem(it, names[it.nodeId] ?: it.nodeId).copy(hidden = it.id !in shownPanes) }
    val containers = nodes.flatMap { node -> node.containers.map { containerItem(it, node).copy(hidden = (node.id to it.id) !in shownContainers) } }
    val places = buildList {
        add(place("Fleet", "one command across the herd", Screen.Fleet, "fleet run broadcast"))
        add(place("What happened", "questions, and what every agent did", Screen.Away, "while you were away digest summary news done changed"))
        if (pulls) add(place("Pull requests", "yours, and the ones waiting on you", Screen.Pulls, "prs github review gh merge"))
        if (autos) add(place("Automations", "when something happens, do something", Screen.Automations, "rules automate triggers autos when if"))
        if (mosaic) add(place("Mosaic", "several panes at once", Screen.Mosaic, "grid tile split"))
        add(place("Settings", "address, pairing, machines", Screen.Setup, "setup nodes machines pair"))
        add(place("Devices", "paired devices", Screen.Devices, "tokens revoke"))
        add(place("Agents", "grants, approvals and what they did", Screen.Agents, "mcp claude grant approve allow deny"))
        add(place("Appearance", "theme, mode and terminal font", Screen.Appearance, "theme dark light colour font"))
        add(place("Notifications", "push and alerts", Screen.Notifications, "push alerts"))
        if (canCreate) {
            for (node in nodes.filter { it.isServing }) {
                add(
                    PaletteItem(
                        "New on ${node.name}",
                        "workspace, tab or agent",
                        PaletteTarget.NewOn(node.id),
                        listOf(PaletteField("new create workspace session", 2), PaletteField(node.name, 3)),
                    ),
                )
            }
        }
        if (canBrowse) {
            for (node in nodes.filter { it.isReachable }) {
                add(
                    PaletteItem(
                        "Files on ${node.name}",
                        "browse from home",
                        PaletteTarget.Files(FilesPlace.Dir(node.id, anchorPane(node.id), "~")),
                        listOf(PaletteField("files browse folder directory git", 2), PaletteField(node.name, 3)),
                    ),
                )
            }
        }
    }
    return panes + containers + places
}

// A query that is filter terms offers them: the focus always, and when they all exclude the
// standing version too. Above every name match, because the query was not a name.
fun filterOffers(query: String): List<PaletteItem> {
    val terms = parseTerms(query) ?: return emptyList()
    val what = terms.groupBy { it.kind }.values.joinToString(" and ") { alts -> alts.joinToString(" or ", transform = ::termWords) }
    val hides = terms.all { it.exclude }
    return listOfNotNull(
        PaletteItem(
            if (hides) "Hide $what for now" else "Focus on $what",
            "until it is cleared",
            PaletteTarget.Focus(terms),
            emptyList(),
        ),
        PaletteItem("Always hide $what", "on this device", PaletteTarget.Stand(terms), emptyList()).takeIf { hides },
    )
}

private fun termWords(term: FilterTerm): String = when (term.kind) {
    TermKind.Machine -> term.value

    TermKind.Tag -> "#${term.value}"

    TermKind.Agent -> "${term.value}'s runs"

    TermKind.Is -> when (term.value) {
        "terminal" -> "terminals"
        "docker" -> "containers"
        "agent" -> "agent runs"
        "waiting" -> "what is waiting"
        "working" -> "what is working"
        else -> "ended sessions"
    }
}

fun commandItems(deck: CommandDeck): List<PaletteItem> = deck.offered().map { command ->
    PaletteItem(
        title = command.title,
        detail = command.group.title,
        target = PaletteTarget.Run(command),
        fields = listOf(PaletteField(command.title, 3), PaletteField("${command.group.title} ${command.words}", 1)),
        chord = deck.keys.label(command).takeIf { deck.keyboard },
    )
}

private fun containerItem(container: ContainerInfo, node: NodeInfo) = PaletteItem(
    title = container.name,
    detail = listOfNotNull(node.name, "container", container.state, container.image).joinToString(" · "),
    target = PaletteTarget.Container(node.id, container.id),
    fields = listOfNotNull(
        PaletteField(container.name, 3),
        PaletteField(node.name, 3),
        container.project?.let { PaletteField(it, 3) },
        container.service?.let { PaletteField(it, 2) },
        PaletteField(container.image, 2),
        PaletteField("container docker ${container.state}", 1),
    ),
)

private fun paneItem(pane: PaneInfo, node: String): PaletteItem {
    val title = paneTitle(pane)
    val path = pane.cwd?.let(::homeRelative).orEmpty()
    val where = listOfNotNull(node, pane.workspace, pane.tab?.let { "tab $it" }).joinToString(" · ")
    return PaletteItem(
        title = title,
        detail = listOf(where, path).filter { it.isNotEmpty() }.joinToString("  "),
        target = PaletteTarget.OpenPane(pane.id),
        status = statusOf(pane),
        fields = listOfNotNull(
            PaletteField(title, 3),
            PaletteField(node, 3),
            pane.workspace?.let { PaletteField(it, 3) },
            pane.label?.let { PaletteField(it, 3) },
            pane.title?.let { PaletteField(it, 3) },
            pane.tab?.let { PaletteField(it, 2) },
            pane.agent?.let { PaletteField(it, 2) },
            pane.cwd?.substringAfterLast('/')?.let { PaletteField(it, 2) },
            PaletteField(path, 1),
            pane.cmd?.let { PaletteField(it, 1) },
            pane.argv?.let { PaletteField(it, 1) },
            pane.fleet?.let { PaletteField("fleet ${it.command}", 1) },
        ),
    )
}

private fun place(title: String, detail: String, screen: Screen, words: String) = PaletteItem(
    title,
    detail,
    PaletteTarget.Go(screen),
    listOf(PaletteField(title, 3), PaletteField(words, 1)),
)

// Every word typed has to land somewhere in the item, and an item ranks by how well each landed.
// Ties keep the input's order, which for an empty query is the sidebar's.
fun paletteSearch(items: List<PaletteItem>, query: String): List<PaletteItem> {
    val commands = onlyCommands(query)
    val words = query.trimStart().removePrefix(COMMAND_PREFIX).lowercase().split(' ').filter { it.isNotEmpty() }
    val offered = items.filter { item -> (item.target as? PaletteTarget.Run)?.let { commands || it.command.listed } ?: !commands }
    if (words.isEmpty()) return offered
    return offered
        .map { item -> item to words.sumOf { word -> bestScore(item, word) ?: return@map item to -1 } }
        .filter { it.second > 0 }
        .sortedByDescending { it.second }
        .map { it.first }
}

const val COMMAND_PREFIX = ">"

fun onlyCommands(query: String): Boolean = query.trimStart().startsWith(COMMAND_PREFIX)

private fun bestScore(item: PaletteItem, word: String): Int? = item.fields.maxOfOrNull { field -> fuzzy(field.text.lowercase(), word) * field.weight }?.takeIf { it > 0 }

internal fun fuzzy(text: String, word: String): Int {
    if (word.isEmpty() || text.isEmpty()) return 0
    if (text.startsWith(word)) return 100
    var at = text.indexOf(word)
    while (at > 0) {
        if (!text[at - 1].isLetterOrDigit()) return 80
        at = text.indexOf(word, at + 1)
    }
    if (text.contains(word)) return 60
    var cursor = 0
    var first = -1
    for (ch in word) {
        val found = text.indexOf(ch, cursor)
        if (found < 0) return 0
        if (first < 0) first = found
        cursor = found + 1
    }
    return 10 + 30 * word.length / (cursor - first)
}
