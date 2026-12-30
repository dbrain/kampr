package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.util.parseIsoMillis
import dev.kampr.shared.wire.PaneInfo

private const val KEY_VISITS = "sessions.visits"
private const val KEY_RESTS = "sessions.rests"
private const val KEY_LAST = "sessions.last"
private const val KEY_VIEW = "sessions.view"

private const val RESTS = 60

enum class ListView(val key: String) { Sessions("sessions"), Machines("machines"), Pulls("pulls") }

// When each session was last looked at, and the three sections that follow from it (docs/36). The
// hub's visits are merged with this device's own, which are all there is on a hub too old to keep
// any and what a read-only device goes by.
@Stable
class SessionBook(private val prefs: Prefs, private val herd: () -> Herd, private val now: () -> Long) {
    private var visits: Map<String, Long> by mutableStateOf(decode(prefs.get(KEY_VISITS)))

    private var rests: List<Rest> by mutableStateOf(restsOf(prefs.get(KEY_RESTS)))

    // Kept apart from `visits`, which forgets a session that is closed.
    private var last: Long = prefs.get(KEY_LAST)?.toLongOrNull() ?: visits.values.maxOrNull() ?: 0L

    // The visits the sections stand on. A row leaves its section on the next open rather than under
    // the finger that opened it, so these lag `visits` by the session in hand.
    private var stood: Map<String, Long> by mutableStateOf(emptyMap())

    var sections: Sections by mutableStateOf(Sections())
        private set

    var view: ListView by mutableStateOf(ListView.entries.firstOrNull { it.key == prefs.get(KEY_VIEW) } ?: ListView.Sessions)
        private set

    var quietOpen: Boolean by mutableStateOf(false)
        private set

    private var inHand: String? by mutableStateOf(null)
    private var before: Long? = null
    private var stamped = 0L

    // The hub's visits land after the herd, and those are what an app just opened is laid out by.
    private var due = true
    private var laidOut = false

    fun show(next: ListView) {
        view = next
        prefs.set(KEY_VIEW, next.key.takeUnless { next == ListView.Sessions })
    }

    fun unfoldQuiet(open: Boolean) {
        quietOpen = open
    }

    fun heat(id: String): Heat = if (id == inHand) Heat.Now else heatOf(visits[id], stood.values.maxOrNull() ?: 0L, rests)

    // A session is on screen: the rest are laid out as they stood without it.
    fun opened(id: String) {
        inHand = id
        before = visits[id]
        lay()
        stamp(id)
        stamped = visits.getValue(id)
    }

    fun left(id: String) {
        stamp(id)
        if (id == inHand) {
            inHand = null
            before = null
        }
    }

    // The app was put away with this open: what changes from here on has not been seen.
    fun away(id: String) = stamp(id)

    fun cameBack() {
        before = inHand?.let(visits::get)
        due = true
        lay()
    }

    fun told(at: Map<String, Long>, theirs: List<Rest>?) {
        inHand?.let { id -> at[id]?.takeIf { it < stamped }?.let { before = maxOf(before ?: 0L, it) } }
        keep(visits + at.filter { (id, seen) -> seen > (visits[id] ?: 0L) })
        theirs?.let { reconcile(it, at) }
        seen(at.values.maxOrNull() ?: 0L)
        if (due) {
            due = false
            lay()
        }
    }

    fun moved(next: Herd) {
        if (!next.known) return
        if (!next.stale) forget(next)
        if (!laidOut) return lay()
        settle(sessions(visits))
    }

    // Between layouts a session may only join the end of what moved, or go because it is gone.
    private fun settle(all: List<Session>) {
        val here = all.mapTo(HashSet()) { it.id }
        val newest = newestLook(sessions(stood))
        val regulars = sections.regulars.filter { it in here }
        val moved = sections.moved.filter { it in here }
        val placed = (regulars + moved).toSet()
        val (came, quiet) = all.filter { it.id !in placed }.partition { hasMoved(it, newest, rests) && !(it.idle && it.id == inHand) }
        sections = Sections(regulars, moved + ids(came), ids(quiet))
    }

    private fun lay() {
        if (!herd().known) return
        laidOut = true
        stood = before.let { was ->
            val id = inHand
            when {
                id == null -> visits
                was == null -> visits - id
                else -> visits + (id to was)
            }
        }
        sections = sectionsOf(sessions(stood), sections.moved, rests)
    }

    private fun sessions(seen: Map<String, Long>): List<Session> = herd().panes.filter { it.fleet == null }.map { it.session(seen[it.id]) }

    private fun stamp(id: String) {
        val at = maxOf(now(), visits[id] ?: 0L)
        if (last > 0) restBetween(last, at)?.let { rest(rests + it) }
        seen(at)
        keep(visits + (id to at))
    }

    // The hub's list is the whole of what it knows. It knows nothing of a visit it was not told, by a
    // read-only device or one just opened, so what this device rested after its newest is kept.
    private fun reconcile(theirs: List<Rest>, at: Map<String, Long>) {
        val heard = maxOf(at.values.maxOrNull() ?: 0L, theirs.maxOfOrNull { it.to } ?: 0L)
        rest(theirs + rests.mapNotNull { restBetween(maxOf(it.from, heard), it.to) })
    }

    private fun rest(next: List<Rest>) {
        rests = next.takeLast(RESTS)
        prefs.set(KEY_RESTS, rests.joinToString("\n") { "${it.from}\t${it.to}" }.ifEmpty { null })
    }

    private fun seen(at: Long) {
        if (at <= last) return
        last = at
        prefs.set(KEY_LAST, at.toString())
    }

    // A pane whose node is missing too is a hub whose peers are not back yet.
    private fun forget(next: Herd) {
        val panes = next.panes.mapTo(HashSet()) { it.id }
        val nodes = next.nodes.mapTo(HashSet()) { it.id }
        keep(visits.filterKeys { it in panes || it.substringBefore('/') !in nodes })
    }

    private fun keep(next: Map<String, Long>) {
        if (next == visits) return
        visits = next
        prefs.set(KEY_VISITS, next.entries.joinToString("\n") { "${it.key}\t${it.value}" }.ifEmpty { null })
    }

    private companion object {
        fun restsOf(text: String?): List<Rest> = text.orEmpty().lines().mapNotNull { line ->
            val (from, to) = line.split('\t').mapNotNull(String::toLongOrNull).takeIf { it.size == 2 } ?: return@mapNotNull null
            Rest(from, to)
        }

        fun decode(text: String?): Map<String, Long> = text.orEmpty().lines().mapNotNull { line ->
            val at = line.substringAfter('\t', "").toLongOrNull() ?: return@mapNotNull null
            line.substringBefore('\t') to at
        }.toMap()
    }
}

// A session nothing has happened in yet changed when it was made.
internal fun PaneInfo.session(visited: Long?): Session = Session(
    id,
    createdUnix,
    maxOf(parseIsoMillis(updatedAt)?.let { (it / 1000).toLong() } ?: 0L, createdUnix ?: 0L),
    visited,
    statusOf(this).let { it == AgentStatus.Idle || it == AgentStatus.Unknown },
)
