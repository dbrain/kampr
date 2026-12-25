package dev.kampr.shared.model

import androidx.compose.runtime.Immutable

// docs/36 §2, as `crates/kampr-tui/tests/fixtures/sections.json` has it for both clients. Every span
// counts back from the newest visit to anything and not from now, so time away moves nothing.
private const val STRETCH = 4 * 3600L
private const val WINDOW = 12 * 3600L
private const val REGULARS = 8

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

fun heatOf(visited: Long?, newest: Long): Heat = when {
    visited == null || visited < newest - WINDOW -> Heat.Cold
    visited < newest - STRETCH -> Heat.Recent
    else -> Heat.Now
}

fun hasMoved(session: Session, newest: Long): Boolean = !session.idle || (session.changed > (session.visited ?: 0L) && session.changed >= newest - WINDOW)

fun sectionsOf(sessions: List<Session>, held: List<String>): Sections {
    val newest = newestLook(sessions)
    val opened = sessions.filter { it.visited != null }.sortedWith(compareByDescending<Session> { it.visited }.then(byCreation))
    val regulars = opened.filterIndexed { at, it ->
        when (heatOf(it.visited, newest)) {
            Heat.Now -> true
            Heat.Recent -> at < REGULARS
            Heat.Cold -> false
        }
    }
    val (moved, quiet) = (sessions - regulars.toSet()).partition { hasMoved(it, newest) }
    return Sections(
        ids(regulars),
        moved.sortedWith(compareBy<Session> { held.indexOf(it.id).let { at -> if (at < 0) Int.MAX_VALUE else at } }.then(byCreation)).map { it.id },
        ids(quiet),
    )
}

internal fun ids(sessions: List<Session>): List<String> = sessions.sortedWith(byCreation).map { it.id }
