package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.model.SubConversation
import dev.kampr.shared.model.UNSEEN_AFTER_MS
import dev.kampr.shared.model.newSendId
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.answering
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.canMessageWorkers
import kotlinx.coroutines.delay

private const val WORKER = "the worker"
private const val FINISHED = "This worker has finished"

// What the foot of a launched conversation offers. Finished is only said where a message could
// have been sent, so a conversation that never takes one has nothing at its foot.
internal enum class WorkerFoot { Reply, Finished }

internal fun workerFoot(pane: PaneState, worker: String, readOnly: Boolean): WorkerFoot? = when {
    readOnly || !pane.abilities.canMessageWorkers -> null
    runningTasks(pane).any { it.id == worker } -> WorkerFoot.Reply
    else -> WorkerFoot.Finished
}

private fun tell(pane: PaneState, worker: String, io: PaneIo, text: String, id: String): Boolean {
    val before = pane.undelivered
    io.send(ClientMsg.ConvoSay(pane.id, worker, text, id))
    return pane.undelivered == before
}

// Under the id it first went by, which is what keeps a second try from being read twice.
internal fun tellAgain(pane: PaneState, state: SubConversation, io: PaneIo, send: PendingSend, at: Double) {
    val left = tell(pane, state.handle, io, send.text, send.id)
    state.sends.resent(send.id, state.turns, emptyList(), left, at)
}

@Composable
internal fun WorkerReply(pane: PaneState, worker: String, io: PaneIo, foot: WorkerFoot, clock: () -> Double, onSent: () -> Unit) {
    if (foot == WorkerFoot.Finished) {
        val tokens = Kampr.tokens
        val safe = LocalSafeArea.current
        Box(
            Modifier
                .fillMaxWidth()
                .absolutePadding(left = safe.left, top = 8.dp, right = safe.right, bottom = 12.dp + safe.bottom),
            contentAlignment = Alignment.Center,
        ) {
            KText(FINISHED, tokens.type.caption, tokens.color.mute, Modifier.announce(FINISHED), maxLines = 1)
        }
        return
    }
    key(worker) {
        Composer(
            agent = WORKER,
            enabled = true,
            answering = answering(LocalConnectionStatus.current, pane.undelivered),
            onSend = { text ->
                val id = newSendId()
                val left = tell(pane, worker, io, text, id)
                val state = pane.sub(worker)
                state.sends.sent(text, state.turns, emptyList(), left, clock(), id)
                onSent()
            },
            draft = pane.subOrNull(worker)?.draft.orEmpty(),
            onDraft = { pane.sub(worker).draft = it },
            takesFiles = false,
        )
    }
}

@Composable
internal fun UnseenInTime(state: SubConversation, clock: () -> Double) {
    for (send in state.sends.all) {
        key(send.id) {
            LaunchedEffect(send.state, send.at) {
                if (send.state != PendingSend.State.Sending) return@LaunchedEffect
                delay((send.at + UNSEEN_AFTER_MS - clock()).toLong().coerceAtLeast(0))
                state.sends.unseen(send.id)
            }
        }
    }
}
