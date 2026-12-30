package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoWould
import dev.kampr.shared.wire.Autos
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg

private const val DROPPED = "the connection dropped before it answered"

@Immutable
data class AutoThing(val key: String, val about: AutoAbout? = null, val failed: String? = null)

@Immutable
data class AutoTried(val would: List<AutoWould>? = null, val failed: String? = null)

@Immutable
data class AutoDid(val what: String, val pane: String?, val queued: String? = null)

// docs/38 on this device. `hub` is null where the node this device is connected to keeps none.
@Stable
class AutosBook(
    private val hub: () -> String?,
    private val writes: () -> Boolean,
    private val send: (ClientMsg) -> Unit,
) {
    var autos: Autos? by mutableStateOf(null)
        private set

    var asking: Boolean by mutableStateOf(false)
        private set

    var failed: String? by mutableStateOf(null)
        private set

    // What was asked for and has not been answered: a rule's or a waiting one's id.
    var working: Set<String> by mutableStateOf(emptySet())
        private set

    var refused: String? by mutableStateOf(null)
        private set

    var did: AutoDid? by mutableStateOf(null)
        private set

    var thing: AutoThing? by mutableStateOf(null)
        private set

    // Null until "Try it" is pressed, and again once the rule it was about has changed.
    var tried: AutoTried? by mutableStateOf(null)
        private set

    private class Pending(val what: String, val done: (ServerMsg.Managed) -> Unit)

    private var node: String? = null
    private var turns = 0
    private val reads = HashMap<String, String>()
    private val pending = HashMap<String, Pending>()

    val changes: Boolean get() = writes()

    fun ask() {
        val hub = hub()
        if (hub == null) {
            asking = false
            failed = "this node keeps no automations"
            return
        }
        if (node != hub) autos = null
        node = hub
        asking = true
        read(AutoOp.ListAll(hub))
    }

    fun look(key: String) {
        val hub = hub() ?: return
        if (thing?.key != key) thing = AutoThing(key)
        read(AutoOp.About(hub, key))
    }

    fun tryOut(rule: AutoRule) {
        val hub = hub() ?: return
        tried = AutoTried()
        read(AutoOp.Try(hub, rule))
    }

    fun forgetTry() {
        tried = null
        reads -= AutoOp.TRY
    }

    fun forgetNews() {
        refused = null
        did = null
    }

    fun turn(rule: AutoRule, on: Boolean) {
        val next = rule.copy(enabled = on)
        autos = autos?.let { held -> held.copy(rules = held.rules.map { if (it.id == rule.id) next else it }) }
        write(rule.id.orEmpty(), { AutoOp.SetRule(it, next) })
    }

    fun pause(on: Boolean) {
        autos = autos?.copy(paused = on)
        write(AutoOp.PAUSE, { AutoOp.Pause(it, on) })
    }

    fun save(rule: AutoRule, saved: () -> Unit) = write(AutoOp.SET, { AutoOp.SetRule(it, rule) }) { saved() }

    fun drop(id: String, dropped: () -> Unit) = write(id, { AutoOp.Drop(it, id) }) { dropped() }

    fun now(rule: AutoRule, key: String) = write(rule.id ?: AutoOp.NOW, { AutoOp.Now(it, rule, key) }) { did = AutoDid(plainText(rule.name), it.pane, it.queued) }

    fun run(id: String) = write(id, { AutoOp.Run(it, id) }) { ack ->
        val name = autos?.waiting?.firstOrNull { it.id == id }?.name ?: autos?.queue?.firstOrNull { it.id == id }?.name
        did = AutoDid(plainText(name.orEmpty()), ack.pane, ack.queued)
    }

    fun dismiss(id: String) = write(id, { AutoOp.Dismiss(it, id) })

    fun acked(ack: ServerMsg.Managed) {
        val rid = ack.rid ?: return
        pending.remove(rid)?.let { return settled(it, ack) }
        if (reads[ack.op] != rid) return
        reads -= ack.op
        val why = ack.why("it was refused").takeIf { !ack.ok }
        when (ack.op) {
            AutoOp.LIST -> {
                asking = false
                failed = why
                if (ack.ok) autos = ack.autos
            }

            AutoOp.ABOUT -> thing = thing?.copy(about = ack.about ?: thing?.about, failed = why)

            AutoOp.TRY -> tried = AutoTried(ack.would.orEmpty().takeIf { ack.ok }, why)
        }
    }

    // The socket these went out on is gone, and so are their answers.
    fun dropped() {
        if (asking) failed = DROPPED
        asking = false
        if (AutoOp.ABOUT in reads) thing = thing?.copy(failed = DROPPED)
        if (AutoOp.TRY in reads) tried = AutoTried(failed = DROPPED)
        reads.clear()
        if (pending.isNotEmpty()) refused = DROPPED
        pending.clear()
        working = emptySet()
    }

    private fun read(op: AutoOp) {
        val rid = rid(op)
        reads[op.op] = rid
        send(ClientMsg.Manage(op, rid))
    }

    private fun write(what: String, op: (String) -> AutoOp, done: (ServerMsg.Managed) -> Unit = {}) {
        val hub = hub()?.takeIf { writes() } ?: return
        if (what in working) return
        forgetNews()
        val asked = op(hub)
        val rid = rid(asked)
        pending[rid] = Pending(what, done)
        working = working + what
        send(ClientMsg.Manage(asked, rid))
    }

    private fun settled(was: Pending, ack: ServerMsg.Managed) {
        working = working - was.what
        if (ack.ok) was.done(ack) else refused = ack.why("it was refused")
        ask()
    }

    private fun rid(op: AutoOp): String = "${op.op}:${++turns}"
}

private fun ServerMsg.Managed.why(otherwise: String): String = message?.let(::plainText)?.takeIf { it.isNotEmpty() } ?: otherwise
