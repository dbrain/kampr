package dev.kampr.shared.ui

import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.FilterTerm
import dev.kampr.shared.model.Filters
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.HerdSearch
import dev.kampr.shared.model.HistoryBook
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.SearchKind
import dev.kampr.shared.model.SearchPrefs
import dev.kampr.shared.model.TermKind
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.parseTerms
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.SearchHit
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CoroutineScope

private const val KEY_STANDING = "filters.standing"
private const val KEY_FOCUS = "filters.focus"
private const val KEY_OUTPUT = "search.output"
private const val KEY_PAUSE = "search.pause"
private const val KEY_MIN = "search.min"
private const val KEY_EVERYWHERE = "search.everywhere"

// What the herd lists need of docs/30's filters: the list under them, and the chips that undo them.
interface HerdFilterIo {
    val filters: Filters get() = Filters()
    fun listed(herd: Herd): Herd = herd
    fun drop(term: FilterTerm, standing: Boolean) = Unit
    fun clearFocus() = Unit
    fun focusMachine(node: NodeInfo) = Unit
}

private object NoFilters : HerdFilterIo

val LocalHerdFilters: ProvidableCompositionLocal<HerdFilterIo> = staticCompositionLocalOf { NoFilters }

data class SearchRow(val kind: SearchKind, val node: String, val hit: SearchHit, val machine: String, val title: String)

// What Ctrl+K finds past the names, as the palette draws it.
interface PaletteSearch {
    fun typed(query: String)
    fun closed()

    // Whether any machine can be asked for more than what it printed, and whether they are.
    val reaches: Boolean get() = false
    val everywhere: Boolean get() = false
    fun reach(on: Boolean) = Unit

    val asked: String?

    // A kind at a time, in `SearchKind`'s order.
    val rows: List<SearchRow>

    // Everything a kind matched, which is more than it listed; null while none of it has answered.
    fun counted(kind: SearchKind): Int?
    val searching: Boolean
    val notes: List<String>
}

@Stable
class Filtering(
    private val prefs: Prefs,
    private val store: KamprStore,
    scope: CoroutineScope,
    send: (ClientMsg) -> Unit,
) : HerdFilterIo,
    PaletteSearch {
    override var filters: Filters by mutableStateOf(Filters.decode(prefs.get(KEY_STANDING), prefs.get(KEY_FOCUS)))
        private set

    var search: SearchPrefs by mutableStateOf(
        SearchPrefs(
            output = prefs.get(KEY_OUTPUT) != "0",
            pauseMs = prefs.get(KEY_PAUSE)?.toIntOrNull() ?: SearchPrefs().pauseMs,
            minChars = prefs.get(KEY_MIN)?.toIntOrNull() ?: SearchPrefs().minChars,
            everywhere = prefs.get(KEY_EVERYWHERE) == "1",
        ),
    )
        private set

    val history = HistoryBook(send, store::archive)
    private val finder = HerdSearch(scope, send)
    private var wide: Boolean? by mutableStateOf(null)
    private var words = ""

    override fun listed(herd: Herd): Herd = herd.filtered(filters.active, history.ended)

    fun focus(terms: List<FilterTerm>) = keep(filters.focusOn(terms))

    fun stand(terms: List<FilterTerm>) = keep(filters.stand(terms))

    override fun drop(term: FilterTerm, standing: Boolean) = keep(filters.drop(term, standing))

    override fun clearFocus() = keep(filters.clearFocus())

    override fun focusMachine(node: NodeInfo) = focus(listOf(FilterTerm(TermKind.Machine, node.name)))

    private fun keep(next: Filters) {
        filters = next
        prefs.set(KEY_STANDING, Filters.encode(next.standing))
        prefs.set(KEY_FOCUS, Filters.encode(next.focus))
        herd(store.herd.value)
    }

    // The archive of each machine shown, while `is:ended` is in force.
    fun herd(herd: Herd) {
        val active = filters.active
        if (!active.wantsEnded || store.status.value !is ConnectionStatus.Live) return history.stop()
        history.want(herd.nodes.filter { active.admitsMachine(it.name, it.tags) }, herd.panes)
    }

    fun disconnected() {
        history.stop()
        finder.clear()
    }

    fun acked(ack: ServerMsg.Managed) {
        history.acked(ack)
        finder.acked(ack)
    }

    fun useSearch(next: SearchPrefs) {
        search = next
        prefs.set(KEY_OUTPUT, if (next.output) null else "0")
        prefs.set(KEY_PAUSE, next.pauseMs.toString())
        prefs.set(KEY_MIN, next.minChars.toString())
        prefs.set(KEY_EVERYWHERE, if (next.everywhere) "1" else null)
        typed(words)
    }

    // A filter term or a command is not text anybody printed.
    override fun typed(query: String) {
        words = query
        val text = query.trim()
        if (text.startsWith(COMMAND_PREFIX) || parseTerms(text) != null) return finder.clear()
        finder.type(text, store.herd.value.nodes, search, everywhere, files = !store.readOnly)
    }

    // What a search was widened to is that search's; the next opens as the settings say.
    override fun closed() {
        wide = null
        typed("")
    }

    override val reaches: Boolean
        get() = store.herd.value.nodes.any { SearchKind.Convos.op in it.ops || SearchKind.Files.op in it.ops }

    override val everywhere: Boolean get() = wide ?: search.everywhere

    override fun reach(on: Boolean) {
        wide = on
        typed(words)
    }

    override val asked: String? get() = finder.query

    // Each machine put its own best first, so the machines' firsts come before any one's second.
    override val rows: List<SearchRow>
        get() {
            val nodes = store.herd.value.nodes.associateBy { it.id }
            return finder.answers
                .flatMap { answer -> answer.hits.mapIndexed { index, hit -> index to rowOf(answer.place.kind, answer.place.node, hit, nodes) } }
                .sortedWith(compareBy({ it.second.kind }, { it.first }, { -(it.second.hit.at ?: 0) }))
                .map { it.second }
        }

    private fun rowOf(kind: SearchKind, node: String, hit: SearchHit, nodes: Map<String, NodeInfo>): SearchRow {
        val title = hit.title ?: store.paneInfo(hit.pane)?.let(::paneTitle) ?: hit.pane.substringAfter('/')
        return SearchRow(kind, node, hit, nodes[node]?.name ?: node, title)
    }

    override fun counted(kind: SearchKind): Int? = finder.answers.filter { it.place.kind == kind }.takeIf { it.isNotEmpty() }?.sumOf { it.total }

    override val searching: Boolean get() = finder.waiting.isNotEmpty()

    override val notes: List<String>
        get() {
            val nodes = store.herd.value.nodes.associateBy { it.id }
            return finder.answers.mapNotNull { answer ->
                val name = nodes[answer.place.node]?.name ?: answer.place.node
                if (answer.unread > 0) return@mapNotNull "$name is still reading ${answer.unread} conversations"
                when (answer.stopped) {
                    null -> null
                    "timeout" -> "$name stopped early: it ran out of time"
                    "bytes" -> "$name stopped early: it read as much as it may"
                    "matches" -> "$name stopped early: too many matches"
                    "repos" -> "$name stopped early: too many repositories"
                    "refused" -> "$name did not search"
                    else -> "$name stopped early"
                }
            }.distinct()
        }
}
