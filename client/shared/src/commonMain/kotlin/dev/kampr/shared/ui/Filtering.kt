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
import dev.kampr.shared.model.HistoryBook
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.OutputSearch
import dev.kampr.shared.model.SearchPrefs
import dev.kampr.shared.model.TermKind
import dev.kampr.shared.model.filtered
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.parseTerms
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.OutputHit
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CoroutineScope

private const val KEY_STANDING = "filters.standing"
private const val KEY_FOCUS = "filters.focus"
private const val KEY_OUTPUT = "search.output"
private const val KEY_PAUSE = "search.pause"
private const val KEY_MIN = "search.min"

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

data class OutputRow(val hit: OutputHit, val machine: String, val title: String)

// Ctrl+K's "In output" section as the palette draws it.
interface PaletteOutput {
    fun typed(query: String)
    val asked: String?
    val rows: List<OutputRow>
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
    PaletteOutput {
    override var filters: Filters by mutableStateOf(Filters.decode(prefs.get(KEY_STANDING), prefs.get(KEY_FOCUS)))
        private set

    var search: SearchPrefs by mutableStateOf(
        SearchPrefs(
            output = prefs.get(KEY_OUTPUT) != "0",
            pauseMs = prefs.get(KEY_PAUSE)?.toIntOrNull() ?: SearchPrefs().pauseMs,
            minChars = prefs.get(KEY_MIN)?.toIntOrNull() ?: SearchPrefs().minChars,
        ),
    )
        private set

    val history = HistoryBook(send, store::archive)
    private val output = OutputSearch(scope, send)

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
        output.clear()
    }

    fun acked(ack: ServerMsg.Managed) {
        history.acked(ack)
        output.acked(ack)
    }

    fun useSearch(next: SearchPrefs) {
        search = next
        prefs.set(KEY_OUTPUT, if (next.output) null else "0")
        prefs.set(KEY_PAUSE, next.pauseMs.toString())
        prefs.set(KEY_MIN, next.minChars.toString())
        if (!next.output) output.clear()
    }

    // A filter term or a command is not text anybody printed.
    override fun typed(query: String) {
        val text = query.trim()
        if (text.startsWith(COMMAND_PREFIX) || parseTerms(text) != null) return output.clear()
        output.type(text, store.herd.value.nodes, search)
    }

    override val asked: String? get() = output.query

    override val rows: List<OutputRow>
        get() {
            val nodes = store.herd.value.nodes.associateBy { it.id }
            return output.answers.flatMap { answer ->
                answer.hits.map { hit ->
                    val title = hit.title ?: store.paneInfo(hit.pane)?.let(::paneTitle) ?: hit.pane.substringAfter('/')
                    OutputRow(hit, nodes[answer.node]?.name ?: answer.node, title)
                }
            }
        }

    override val searching: Boolean get() = output.waiting.isNotEmpty()

    override val notes: List<String>
        get() {
            val nodes = store.herd.value.nodes.associateBy { it.id }
            return output.answers.mapNotNull { answer ->
                val name = nodes[answer.node]?.name ?: answer.node
                when (answer.stopped) {
                    null -> null
                    "timeout" -> "$name stopped early: it ran out of time"
                    "bytes" -> "$name stopped early: it read as much as it may"
                    "refused" -> "$name did not search"
                    else -> "$name stopped early"
                }
            }
        }
}
