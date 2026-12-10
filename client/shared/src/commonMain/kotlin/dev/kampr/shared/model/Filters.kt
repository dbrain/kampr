package dev.kampr.shared.model

import androidx.compose.runtime.Immutable

// docs/30 §2. A term is one of these kinds, an include or (with `-`) an exclude.
enum class TermKind { Machine, Is, Tag, Agent }

val IS_WORDS: List<String> = listOf("terminal", "docker", "agent", "waiting", "working", "ended")

@Immutable
data class FilterTerm(val kind: TermKind, val value: String, val exclude: Boolean = false) {
    val text: String
        get() = (if (exclude) "-" else "") + when (kind) {
            TermKind.Machine -> "@$value"
            TermKind.Is -> "is:$value"
            TermKind.Tag -> "#$value"
            TermKind.Agent -> "agent:$value"
        }

    fun hits(item: Listed): Boolean = when (kind) {
        TermKind.Machine -> item.machine.lowercase().startsWith(value.lowercase())
        TermKind.Is -> value in item.kinds
        TermKind.Tag -> value in item.tags || value in item.machineTags
        TermKind.Agent -> item.grant.equals(value, ignoreCase = true)
    }
}

// A grant is named by a person and may hold spaces; every other kind is one word.
fun parseTerm(text: String): FilterTerm? {
    val trimmed = text.trim()
    val exclude = trimmed.startsWith('-')
    val body = trimmed.removePrefix("-")
    val term = when {
        body.startsWith("agent:", ignoreCase = true) -> body.drop("agent:".length).trim().takeIf { it.isNotEmpty() }?.let { FilterTerm(TermKind.Agent, it) }
        body.any(Char::isWhitespace) -> null
        body.startsWith("@") -> body.drop(1).takeIf { it.isNotEmpty() }?.let { FilterTerm(TermKind.Machine, it) }
        body.startsWith("is:", ignoreCase = true) -> body.drop("is:".length).lowercase().takeIf { it in IS_WORDS }?.let { FilterTerm(TermKind.Is, it) }
        body.startsWith("#") -> body.drop(1).let(::tagOf)?.let { FilterTerm(TermKind.Tag, it) }
        else -> null
    }
    return term?.copy(exclude = exclude)
}

// Terms typed together, as Ctrl+K takes them. `agent:` takes the rest of the line, since a grant's
// name may hold spaces. Null unless every word is a term: anything else is a search.
fun parseTerms(text: String): List<FilterTerm>? {
    val words = text.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
    val terms = mutableListOf<FilterTerm>()
    for ((i, word) in words.withIndex()) {
        if (word.removePrefix("-").startsWith("agent:", ignoreCase = true)) {
            terms += parseTerm(words.drop(i).joinToString(" ")) ?: return null
            break
        }
        terms += parseTerm(word) ?: return null
    }
    return terms.distinct().ifEmpty { null }
}

// What a term is matched against: a pane, a container or an archived session. `machineTags` are
// the machine's (docs/30 §4), which a `#tag` matches as if the item carried them.
data class Listed(
    val machine: String,
    val kinds: Set<String>,
    val tags: List<String> = emptyList(),
    val grant: String? = null,
    val machineTags: List<String> = emptyList(),
)

// Includes of one kind are alternatives and different kinds must all hold; an exclude removes
// whatever it matches.
@Immutable
data class Filter(val terms: List<FilterTerm> = emptyList()) {
    private val includes = terms.filterNot { it.exclude }.groupBy { it.kind }

    val wantsEnded: Boolean get() = includes[TermKind.Is].orEmpty().any { it.value == "ended" }

    // Whether a machine with nothing left in it is still worth its header: only a machine term or
    // an exclude leaves the empty ones standing.
    val narrowsContent: Boolean get() = includes.keys.any { it != TermKind.Machine }

    fun admits(item: Listed): Boolean = terms.none { it.exclude && it.hits(item) } && includes.values.all { alts -> alts.any { it.hits(item) } }

    // An excluded tag the machine carries takes it away whole, heading and all.
    fun admitsMachine(name: String, tags: List<String> = emptyList()): Boolean {
        val machine = Listed(name, emptySet(), machineTags = tags)
        return terms.none { it.exclude && (it.kind == TermKind.Machine || it.kind == TermKind.Tag) && it.hits(machine) } &&
            includes[TermKind.Machine].orEmpty().let { alts -> alts.isEmpty() || alts.any { it.hits(machine) } }
    }
}

// A standing filter is kept per device; a focus holds until it is cleared, and clearing it leaves
// the standing ones alone.
@Immutable
data class Filters(val standing: List<FilterTerm> = emptyList(), val focus: List<FilterTerm> = emptyList()) {
    val active: Filter get() = Filter((standing + focus).distinct())

    val any: Boolean get() = standing.isNotEmpty() || focus.isNotEmpty()

    // A new machine focus replaces the old: "just these machines" is what the press means.
    fun focusOn(terms: List<FilterTerm>): Filters = copy(focus = focus.filterNot { old -> terms.any { it.kind == old.kind && it.exclude == old.exclude } } + terms)

    fun stand(terms: List<FilterTerm>): Filters = copy(standing = standing.filterNot { it in terms } + terms, focus = focus - terms.toSet())

    fun drop(term: FilterTerm, standing: Boolean): Filters = if (standing) copy(standing = this.standing - term) else copy(focus = focus - term)

    fun clearFocus(): Filters = copy(focus = emptyList())

    companion object {
        fun encode(terms: List<FilterTerm>): String? = terms.joinToString("\n") { it.text }.ifEmpty { null }

        fun decode(standing: String?, focus: String?): Filters = Filters(terms(standing), terms(focus))

        private fun terms(text: String?): List<FilterTerm> = text.orEmpty().lines().mapNotNull(::parseTerm).distinct()
    }
}
