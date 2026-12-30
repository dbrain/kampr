package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable

// docs/37 §8: what the pull request of one branch says. `state`, `review`, `checks` and `how` are
// open to more words, and `more` counts what was left out of a list.
@Immutable
@Serializable
data class BranchPull(
    val at: Long = 0,
    val url: String = "",
    val number: Long = 0,
    val title: String = "",
    val author: String = "",
    val state: String = "",
    val review: String? = null,
    val checks: String? = null,
    val passed: Int = 0,
    val pending: Int = 0,
    @Serializable(with = PullCheckList::class) val failing: List<PullCheck> = emptyList(),
    @Serializable(with = PullThreadList::class) val threads: List<PullThread> = emptyList(),
    @Serializable(with = PullSaidList::class) val said: List<PullSaid> = emptyList(),
    val more: Map<String, Int> = emptyMap(),
)

@Immutable
@Serializable
data class PullCheck(
    val name: String = "",
    val url: String? = null,
    val summary: String? = null,
    @Serializable(with = PullNoteList::class) val notes: List<PullNote> = emptyList(),
)

@Immutable
@Serializable
data class PullNote(val path: String = "", val line: Int? = null, val text: String = "")

// `line` is absent on one about a whole file, or whose line is gone.
@Immutable
@Serializable
data class PullThread(
    val id: String,
    val path: String = "",
    val line: Int? = null,
    val from: Int? = null,
    val side: String = "new",
    val resolved: Boolean = false,
    val outdated: Boolean = false,
    val url: String? = null,
    @Serializable(with = PullSaidList::class) val said: List<PullSaid> = emptyList(),
)

// `how` and `url` are a review's, and absent on what is said in a thread.
@Immutable
@Serializable
data class PullSaid(
    val who: String = "",
    val bot: Boolean = false,
    val `when`: Long = 0,
    val how: String? = null,
    val text: String = "",
    val url: String? = null,
)

object PullCheckList : LenientList<PullCheck>(PullCheck.serializer())

object PullNoteList : LenientList<PullNote>(PullNote.serializer())

object PullThreadList : LenientList<PullThread>(PullThread.serializer())

object PullSaidList : LenientList<PullSaid>(PullSaid.serializer())
