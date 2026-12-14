package dev.kampr.shared.model

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.DockerAction
import dev.kampr.shared.wire.DockerDetail
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.dockerDetailOf
import dev.kampr.shared.wire.mergedDetail
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

const val DOCKER_DETAIL_PERIOD_MS = 3_000L

// The detail sheet's live half (docs/19). A node that says `docker.watch` is watched once and pushes
// what moved; an older one is asked `docker.detail` on open and every three seconds, each ask from
// the last answer's cursor. Either way a frame is laid over what is held by the same rule. Held by
// the app rather than the sheet, so the watch stops with the sheet however it closes and never
// outlives it in a composition nobody is drawing.
//
// The acks are read off the unconflated stream: a poll answering in the same frame as a shell or a
// refusal would otherwise replace it in the store's single slot before the sheet saw it.
class ContainerWatch(
    private val scope: CoroutineScope,
    private val send: (ManageOp) -> Unit,
    private val post: (ClientMsg) -> Unit = {},
    private val pushes: () -> Boolean = { false },
    private val shellOpened: (String?) -> Unit = {},
) {
    var watching: Pair<String, String>? by mutableStateOf(null)
        private set

    var detail: DockerDetail? by mutableStateOf(null)
        private set

    var refusal: String? by mutableStateOf(null)
        private set

    private var poll: Job? = null

    private var held: JsonObject? = null

    // The live watch's rid; null while asking instead, or with nothing open.
    private var rid: Int? = null
    private var nextRid = 1

    private fun askOnce(node: String, id: String) = send(ManageOp.Docker(DockerAction.Detail, node, id, since = (held?.get("cursor") as? JsonPrimitive)?.content))

    fun act(op: ManageOp) {
        refusal = null
        send(op)
    }

    fun watch(node: String, id: String) {
        if (watching == node to id) return
        stop()
        watching = node to id
        if (pushes()) follow(node, id) else askEvery()
    }

    // A socket that dropped took its watches with it.
    fun reconnected() {
        val (node, id) = watching ?: return
        if (rid == null) return
        held = null
        if (pushes()) follow(node, id) else askEvery()
    }

    fun pushed(msg: ServerMsg.DockerDetail) {
        if (msg.rid != rid) return
        val (node, id) = watching ?: return
        when (val merged = mergedDetail(held, msg.detail)) {
            null -> {
                post(ClientMsg.DockerUnwatch(msg.rid))
                held = null
                follow(node, id)
            }

            else -> take(merged, id)
        }
    }

    fun ended(msg: ServerMsg.DockerError) {
        if (msg.rid != rid) return
        rid = null
        if (msg.code != "unsupported") refusal = msg.message.ifEmpty { msg.code }
        askEvery()
    }

    private fun follow(node: String, id: String) {
        val next = nextRid++
        rid = next
        post(ClientMsg.DockerWatch(next, node, id))
    }

    private fun askEvery() {
        val (node, id) = watching ?: return
        poll?.cancel()
        poll = scope.launch {
            while (true) {
                askOnce(node, id)
                delay(DOCKER_DETAIL_PERIOD_MS)
            }
        }
    }

    fun refresh() {
        val (node, id) = watching ?: return
        askOnce(node, id)
    }

    fun stop() {
        rid?.let { post(ClientMsg.DockerUnwatch(it)) }
        rid = null
        poll?.cancel()
        poll = null
        watching = null
        held = null
        detail = null
        refusal = null
    }

    fun acked(ack: ServerMsg.Managed) {
        val (_, id) = watching ?: return
        when {
            !ack.op.startsWith("docker.") -> Unit
            !ack.ok -> refusal = ack.message ?: ack.code ?: "${ack.op} was refused."
            ack.op == "docker.detail" -> ack.detail?.let { mergedDetail(held, it) }?.let { take(it, id) }
            ack.op == "docker.shell" -> shellOpened(ack.id)
            else -> if (rid == null) refresh()
        }
    }

    private fun take(merged: JsonObject, id: String) {
        val got = (merged["id"] as? JsonPrimitive)?.content
        if (!got.isNullOrEmpty() && got != id) return
        dockerDetailOf(merged)?.let {
            held = merged
            detail = it
        }
    }
}
