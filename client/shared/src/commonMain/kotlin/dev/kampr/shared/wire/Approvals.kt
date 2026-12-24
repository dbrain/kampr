package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

// One thing an agent device asked to do that its grant would not let it do unasked (docs/28).
// `node` is an id; the herd names it.
@Immutable
@Serializable
data class Approval(
    val id: String,
    val grant: String = "",
    val action: String = "",
    val node: String = "",
    val cwd: String? = null,
    val pane: String? = null,
    val summary: String = "",
    val state: String = "pending",
    val at: Long = 0,
    @SerialName("expires_at") val expiresAt: Long = 0,
    // Which of the grant's agents asked: one grant serves every agent on its machine.
    val session: String? = null,
    // The other end of a copy between two machines, which one answer covers as well.
    val also: ApprovalPlace? = null,
) {
    val asker: String get() = session?.let { "$grant · $it" } ?: grant
}

@Immutable
@Serializable
data class ApprovalPlace(val action: String = "", val node: String = "", val cwd: String? = null)

enum class Decision(val wire: String) {
    Allow("allow"),
    Always("always"),
    Deny("deny"),
    ;

    companion object {
        fun of(wire: String?): Decision? = entries.firstOrNull { it.wire == wire }
    }
}

// A pending ask lapses on the node when it expires, and no frame says so.
fun List<Approval>.waiting(nowMillis: Double): List<Approval> = filter { it.state == "pending" && it.expiresAt * 1000.0 > nowMillis }
    .sortedByDescending { it.at }
