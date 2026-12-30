package dev.kampr.shared.review

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs
import kotlinx.serialization.KSerializer
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json

private const val KEY_REVIEWS = "git.reviews"
private const val KEY_VIEWED = "git.viewed"

// Ticks are only a convenience, so the oldest repositories go rather than the browser's storage
// filling with them.
private const val REPOS_TICKED = 40
private const val FILES_TICKED = 1000

private val json = Json { ignoreUnknownKeys = true }

internal fun <T> Prefs.map(key: String, of: KSerializer<T>): Map<String, T> = get(key)
    ?.let { runCatching { json.decodeFromString(MapSerializer(String.serializer(), of), it) }.getOrNull() }
    .orEmpty()

internal fun <T> Prefs.keep(key: String, of: KSerializer<T>, map: Map<String, T>) = set(key, if (map.isEmpty()) null else json.encodeToString(MapSerializer(String.serializer(), of), map))

data class ReviewKey(val node: String, val root: String, val branch: String) {
    internal val stored: String get() = "$node\n$root\n$branch"
}

// A review waiting to be sent, kept on this device by node, root and branch (docs/33).
@Stable
class Reviews(private val prefs: Prefs = MemoryPrefs()) {
    private var held by mutableStateOf(prefs.map(KEY_REVIEWS, Review.serializer()))

    fun of(key: ReviewKey): Review = held[key.stored] ?: Review()

    fun write(key: ReviewKey, comment: ReviewComment) = change(key) { review ->
        val at = review.comments.indexOfFirst { it.id == comment.id }
        review.copy(comments = if (at < 0) review.comments + comment else review.comments.toMutableList().also { it[at] = comment })
    }

    fun remove(key: ReviewKey, id: String) = change(key) { review -> review.copy(comments = review.comments.filter { it.id != id }) }

    fun note(key: ReviewKey, note: String) = change(key) { it.copy(note = note) }

    fun clear(key: ReviewKey) = change(key) { Review() }

    private fun change(key: ReviewKey, to: (Review) -> Review) {
        val next = to(of(key))
        held = if (next.isEmpty) held - key.stored else held + (key.stored to next)
        prefs.keep(KEY_REVIEWS, Review.serializer(), held)
    }
}

// Files ticked as read, each by the patch it was read as: one that has changed since is unread.
@Stable
class Viewed(private val prefs: Prefs = MemoryPrefs()) {
    private val ticks = MapSerializer(String.serializer(), String.serializer())
    private var held by mutableStateOf(prefs.map(KEY_VIEWED, ticks))

    fun has(node: String, root: String, file: String, patch: String): Boolean = held["$node\n$root"]?.get(file) == printOf(patch)

    fun tick(node: String, root: String, file: String, patch: String, on: Boolean) {
        val repo = "$node\n$root"
        val files = held[repo].orEmpty()
        val kept = (files - file).entries.toList().takeLast(FILES_TICKED - 1).associate { it.toPair() }
        val next = if (on) kept + (file to printOf(patch)) else kept
        val rest = held - repo
        held = if (next.isEmpty()) rest else (rest.entries.toList().takeLast(REPOS_TICKED - 1).associate { it.toPair() } + (repo to next))
        prefs.keep(KEY_VIEWED, ticks, held)
    }
}

// FNV-1a, which is the same in every build, where `hashCode` is only promised within one.
private fun printOf(patch: String): String = patch.fold(-0x340d631b7bdddcdbL) { hash, c -> (hash xor c.code.toLong()) * 0x100000001b3L }.toULong().toString(16)
