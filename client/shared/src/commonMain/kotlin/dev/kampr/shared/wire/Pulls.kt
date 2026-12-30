package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable

// docs/37 §3: the hub's list. `group`, `why`, `review`, `checks` and `state` are open to more words.
@Immutable
@Serializable
data class Pulls(
    val at: Long = 0,
    @Serializable(with = PullList::class) val prs: List<PullRequest> = emptyList(),
    val more: Map<String, Int> = emptyMap(),
    @Serializable(with = PullAccountList::class) val accounts: List<PullAccount> = emptyList(),
    val notify: Map<String, String> = emptyMap(),
)

@Immutable
@Serializable
data class PullRequest(
    val url: String,
    val host: String = "",
    val repo: String = "",
    val number: Long = 0,
    val title: String = "",
    val author: String = "",
    val login: String = "",
    val state: String = "",
    val updated: Long = 0,
    val group: String = "",
    val why: String = "",
    val who: String? = null,
    val `when`: Long = 0,
    val others: Int = 0,
    val review: String? = null,
    val checks: String? = null,
    val bot: PullBot? = null,
    val loud: Boolean = false,
    // The sessions whose directory has its branch checked out.
    @Serializable(with = StringList::class) val panes: List<String> = emptyList(),
)

@Immutable
@Serializable
data class PullBot(val who: String = "", val `when`: Long = 0)

@Immutable
@Serializable
data class PullAccount(
    val host: String = "",
    val login: String = "",
    val node: String = "",
    val blocked: List<String> = emptyList(),
    val trouble: String? = null,
)

object PullList : LenientList<PullRequest>(PullRequest.serializer())

object PullAccountList : LenientList<PullAccount>(PullAccount.serializer())

enum class PullNotify(val wire: String) { Named("named"), List("list"), Muted("muted") }
