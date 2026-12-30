package dev.kampr.shared.model

import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.PullNotify
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls

internal const val CHANGED = "changed"

private val OPEN = listOf("needs" to "Needs you", "mine" to "Yours", CHANGED to "Changed since you looked")
private val FOLDED = listOf("team" to "Your teams", "bots" to "Bots", "old" to "Older than 30 days")
private val KNOWN = (OPEN + FOLDED).mapTo(HashSet()) { it.first }

data class PullSection(val group: String, val title: String, val rows: List<PullRequest>, val unsent: Int, val folded: Boolean) {
    val count: Int get() = rows.size + unsent
}

// A group from a newer hub stands open under its own word, before the folded ones.
fun Pulls.sections(): List<PullSection> {
    val rows = prs.groupBy { it.group }
    val unknown = (rows.keys + more.keys).filter { it !in KNOWN }.map { it to plainText(it).replaceFirstChar(Char::uppercase).ifEmpty { "Other" } }
    fun section(named: Pair<String, String>, folded: Boolean) = PullSection(named.first, named.second, rows[named.first].orEmpty(), (more[named.first] ?: 0).coerceAtLeast(0), folded)
    return (OPEN.map { section(it, false) } + unknown.map { section(it, false) } + FOLDED.map { section(it, true) }).filter { it.count > 0 }
}

// What decides for a repository, and whose setting it is: null is nobody's, which is the default.
data class PullRule(val mode: String, val from: String?)

fun Pulls.ruleFor(repo: String): PullRule {
    val from = listOf(repo, repo.substringBefore('/')).firstOrNull { it in notify }
    return PullRule(from?.let(notify::getValue) ?: PullNotify.Named.wire, from)
}

val Pulls.muted: List<String> get() = notify.filterValues { it == PullNotify.Muted.wire }.keys.sorted()
