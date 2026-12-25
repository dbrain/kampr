package dev.kampr.shared.model

import androidx.compose.runtime.Immutable

// docs/36 §2, as `crates/kampr-tui/tests/fixtures/sections.json` has it for both clients. Every span
// counts back from the newest visit to anything and not from now, and in hours Kampr was in use, so
// time away moves nothing.
private const val STRETCH = 4 * 3600L
private const val WINDOW = 12 * 3600L
private const val REGULARS = 8

// More than a stretch between one visit and the next. Unix seconds.
@Immutable
data class Rest(val from: Long, val to: Long)

fun restBetween(from: Long, to: Long): Rest? = Rest(from, to).takeIf { to - from > STRETCH }

private fun List<Rest>.used(at: Long): Long = at - sumOf { maxOf(0L, minOf(at, it.to) - it.from) }

@Immutable
data class Session(val id: String, val created: Long?, val changed: Long, val visited: Long?, val idle: Boolean)

@Immutable
data class Sections(
    val regulars: List<String> = emptyList(),
    val moved: List<String> = emptyList(),
    val quiet: List<String> = emptyList(),
) {
    // A list that is nothing but a fold shows nobody anything.
    val onlyQuiet: Boolean get() = regulars.isEmpty() && moved.isEmpty()
}

// How lately a session was opened, which is what an idle one's mark says.
enum class Heat { Now, Recent, Cold }

private val byCreation = compareBy<Session>({ it.created ?: Long.MAX_VALUE }, { it.id })

fun newestLook(sessions: List<Session>): Long = sessions.mapNotNull { it.visited }.maxOrNull() ?: sessions.maxOfOrNull { it.changed } ?: 0L

fun heatOf(visited: Long?, newest: Long, rests: List<Rest>): Heat {
    val ago = rests.used(newest) - rests.used(visited ?: return Heat.Cold)
    return when {
        ago > WINDOW -> Heat.Cold
        ago > STRETCH -> Heat.Recent
        else -> Heat.Now
    }
}

fun hasMoved(session: Session, newest: Long, rests: List<Rest>): Boolean = !session.idle || (session.changed > (session.visited ?: 0L) && rests.used(newest) - rests.used(session.changed) <= WINDOW)

fun sectionsOf(sessions: List<Session>, held: List<String>, rests: List<Rest>): Sections {
    val newest = newestLook(sessions)
    val opened = sessions.filter { it.visited != null }.sortedWith(compareByDescending<Session> { it.visited }.then(byCreation))
    val regulars = opened.filterIndexed { at, it ->
        when (heatOf(it.visited, newest, rests)) {
            Heat.Now -> true
            Heat.Recent -> at < REGULARS
            Heat.Cold -> false
        }
    }
    val (moved, quiet) = (sessions - regulars.toSet()).partition { hasMoved(it, newest, rests) }
    return Sections(
        ids(regulars),
        moved.sortedWith(compareBy<Session> { held.indexOf(it.id).let { at -> if (at < 0) Int.MAX_VALUE else at } }.then(byCreation)).map { it.id },
        ids(quiet),
    )
}

internal fun ids(sessions: List<Session>): List<String> = sessions.sortedWith(byCreation).map { it.id }
