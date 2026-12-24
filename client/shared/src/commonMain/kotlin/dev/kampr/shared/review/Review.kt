package dev.kampr.shared.review

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class ReviewSide {
    @SerialName("old")
    Old,

    @SerialName("new")
    New,
}

// `lines` are the lines as they read when the comment was written, which is how one whose lines
// have since changed is told from one still in place.
@Immutable
@Serializable
data class ReviewComment(
    val id: String,
    val path: String,
    val side: ReviewSide,
    val first: Int,
    val last: Int,
    val lines: List<String>,
    val said: String,
    // The diff it was made on: a commit's sha, `ON_BRANCH`, or null for what is not committed. The
    // same number is another line in another of them.
    val of: String? = null,
) {
    val where: String get() = "$path:$first" + if (last > first) "-$last" else ""
}

@Immutable
@Serializable
data class Review(val comments: List<ReviewComment> = emptyList(), val note: String = "") {
    val isEmpty: Boolean get() = comments.isEmpty() && note.isBlank()
}

const val ON_BRANCH = "branch"

private val READING_ORDER = compareBy<ReviewComment>({ it.path }, { it.first }, { it.last })

fun Review.ordered(): List<ReviewComment> = comments.sortedWith(READING_ORDER)

fun commentCount(n: Int): String = if (n == 1) "1 comment" else "$n comments"

// docs/33: the same message from every client.
fun Review.message(branch: String): String = buildList {
    add("Review of $branch, ${commentCount(comments.size)}:")
    ordered().forEachIndexed { at, comment -> add("${at + 1}. ${written(comment)}") }
    if (note.isNotBlank()) add(note.trim())
}.joinToString("\n\n")

private fun written(comment: ReviewComment): String {
    val body = comment.lines.joinToString("\n")
    val fence = "`".repeat(maxOf(3, longestRun(body) + 1))
    val tag = comment.path.substringAfterLast('/').substringAfterLast('.', "")
    val removed = when {
        comment.side == ReviewSide.New -> ""
        comment.last > comment.first -> " (removed lines)"
        else -> " (removed line)"
    }
    return "${comment.where}$removed\n$fence$tag\n$body\n$fence\n${comment.said.trim()}"
}

private fun longestRun(text: String): Int = Regex("`+").findAll(text).maxOfOrNull { it.value.length } ?: 0
