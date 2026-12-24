package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

// docs/35: what one agent did in a window, as its own machine tells it. `state` is `asking`,
// `stuck`, `working`, `stopped` or `finished`, and open to more.
@Immutable
@Serializable
data class AwayAgent(
    val pane: String,
    val agent: String = "",
    val state: String = "",
    val question: String? = null,
    val trouble: String? = null,
    val quiet: Long? = null,
    val asked: String? = null,
    val asks: Int = 0,
    val did: String? = null,
    val turn: String? = null,
    val files: List<AwayFile> = emptyList(),
    val changed: Int = 0,
    val tools: Int = 0,
    val workers: Int = 0,
    val links: List<AwayLink> = emptyList(),
    val ended: Long = 0,
    val busy: Long = 0,
    val repo: AwayRepo? = null,
    val summary: AwaySummary? = null,
)

@Immutable
@Serializable
data class AwayFile(val path: String, val added: Int = 0, val removed: Int = 0)

@Immutable
@Serializable
data class AwayLink(val url: String, val pr: Boolean = false)

// The repository the work is in, whoever committed to it.
@Immutable
@Serializable
data class AwayRepo(
    val root: String,
    val branch: String? = null,
    val commits: List<String> = emptyList(),
    val committed: Int = 0,
    val uncommitted: Int = 0,
)

// `usd` is list price, whoever pays.
@Immutable
@Serializable
data class AwaySummary(
    val text: String,
    val model: String = "",
    val usd: Double = 0.0,
    @SerialName("tokens_in") val tokensIn: Long = 0,
    @SerialName("tokens_out") val tokensOut: Long = 0,
)
