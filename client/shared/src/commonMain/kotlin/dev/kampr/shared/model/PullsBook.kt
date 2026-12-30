package dev.kampr.shared.model

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PullNotify
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.serialization.Serializable

private const val KEY_TOLD = "pulls.told"

private const val LIST = "${ManageOp.PullsList.OP}:"
private const val NOTIFY = "${ManageOp.PullsNotify.OP}:"
private const val SEEN = "${ManageOp.PullsSeen.OP}:"

private const val DROPPED = "the connection dropped before it answered"

@Serializable
private data class ToldPulls(val node: String, val pulls: Pulls)

private data class Saving(val turn: Int, val mode: PullNotify?)

// docs/37 on this device: the hub's last answer, kept and drawn while the next is asked for.
// `hub` is null where the node this device is connected to does not list pull requests.
@Stable
class PullsBook(
    private val prefs: Prefs,
    private val hub: () -> String?,
    private val writes: () -> Boolean,
    private val send: (ClientMsg) -> Unit,
) {
    private var told: ToldPulls? by mutableStateOf(prefs.get(KEY_TOLD)?.let { runCatching { Wire.json.decodeFromString<ToldPulls>(it) }.getOrNull() })

    val pulls: Pulls? get() = told?.pulls

    private var asking: Boolean by mutableStateOf(false)
    private var awaiting: Boolean by mutableStateOf(false)
    val waiting: Boolean get() = asking || awaiting

    private var watching = false

    var failed: String? by mutableStateOf(null)
        private set

    private var saves: Map<String, Saving> by mutableStateOf(emptyMap())

    val saving: Set<String> get() = saves.keys

    // Why a setting was not kept, by the repository or organisation it was for.
    var unsaved: Map<String, String> by mutableStateOf(emptyMap())
        private set

    var unmarked: String? by mutableStateOf(null)
        private set

    private var asks = 0
    private var turns = 0

    // When each opened row had last moved. An answer already on its way when it was opened does not
    // know, so every answer is read against these.
    private val seen = HashMap<String, Long>()
    private val telling = HashSet<String>()

    fun ask(fresh: Boolean = false) {
        val node = hub()
        if (node == null) {
            asking = false
            failed = "this node does not list pull requests"
            return
        }
        if (told?.node != node) told = null
        asks++
        asking = true
        failed = null
        send(ClientMsg.Manage(ManageOp.PullsList(node, fresh), "$LIST$asks"))
    }

    // The hub pushes the list from now until this is turned off or the socket goes, the first at once.
    fun watch(on: Boolean) {
        if (on == watching) return
        watching = on
        awaiting = on
        if (on && told?.node != hub()) told = null
        send(if (on) ClientMsg.PullsWatch else ClientMsg.PullsUnwatch)
    }

    fun pushed(pulls: Pulls) {
        val node = hub() ?: return
        awaiting = false
        if (!asking) failed = null
        keep(ToldPulls(node, pulls.afterSeen()))
    }

    fun see(row: PullRequest) {
        val node = hub()?.takeIf { writes() } ?: return
        unmarked = null
        seen[row.url] = row.updated
        telling += row.url
        told?.let { keep(it.copy(pulls = it.pulls.afterSeen())) }
        send(ClientMsg.Manage(ManageOp.PullsSeen(node, listOf(row.url)), "$SEEN${row.url}"))
    }

    fun notify(name: String, mode: PullNotify?) {
        val node = hub()?.takeIf { writes() } ?: return
        turns++
        unsaved = unsaved - name
        saves = saves + (name to Saving(turns, mode))
        send(ClientMsg.Manage(ManageOp.PullsNotify(node, name, mode), "$NOTIFY$turns:$name"))
    }

    fun acked(ack: ServerMsg.Managed) {
        val rid = ack.rid ?: return
        when {
            rid.startsWith(LIST) -> listed(rid.removePrefix(LIST), ack)
            rid.startsWith(NOTIFY) -> notified(rid.removePrefix(NOTIFY), ack)
            rid.startsWith(SEEN) -> marked(rid.removePrefix(SEEN), ack)
        }
    }

    private fun listed(asked: String, ack: ServerMsg.Managed) {
        if (asked != asks.toString()) return
        asking = false
        val pulls = ack.pulls
        val node = hub()
        if (!ack.ok || pulls == null || node == null) {
            failed = ack.why("the answer had no list in it")
            return
        }
        keep(ToldPulls(node, pulls.afterSeen()))
    }

    private fun notified(asked: String, ack: ServerMsg.Managed) {
        val name = asked.substringAfter(':')
        val save = saves[name]?.takeIf { it.turn.toString() == asked.substringBefore(':') } ?: return
        saves = saves - name
        if (!ack.ok) {
            unsaved = unsaved + (name to ack.why("no reason was given"))
            return
        }
        told?.let {
            val notify = if (save.mode == null) it.pulls.notify - name else it.pulls.notify + (name to save.mode.wire)
            keep(it.copy(pulls = it.pulls.copy(notify = notify)))
        }
        ask()
    }

    private fun marked(url: String, ack: ServerMsg.Managed) {
        telling -= url
        if (ack.ok) return
        seen -= url
        unmarked = ack.why("no reason was given")
    }

    private fun ServerMsg.Managed.why(otherwise: String): String = message?.let(::plainText)?.takeIf { it.isNotEmpty() } ?: otherwise

    private fun Pulls.afterSeen(): Pulls = copy(
        prs = prs.mapNotNull { row ->
            val at = seen[row.url]
            when {
                at == null || row.updated > at -> row
                row.group == CHANGED -> null
                else -> row.copy(loud = false)
            }
        },
    )

    private fun keep(next: ToldPulls) {
        told = next
        prefs.set(KEY_TOLD, Wire.json.encodeToString(next))
    }

    // The socket these went out on is gone, and so are their answers.
    fun dropped() {
        if (waiting) failed = DROPPED
        asking = false
        awaiting = false
        watching = false
        unsaved = unsaved + saves.mapValues { DROPPED }
        saves = emptyMap()
        seen -= telling
        telling.clear()
    }
}
