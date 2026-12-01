package dev.kampr.conversation

import dev.kampr.shared.model.BRACKETED_PASTE
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.model.PendingSend
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.canUnqueue

// Claude's own key for it: every queued message back into its box, above a draft, the turn left
// running (#712). The box is the pane's line, so the words come back to the reply box with it. With
// nothing queued the same key is its history, so it is sent once and not until the queue has moved.
private const val CLAUDES_UP = "\u001b[A"
private const val RECALL_SETTLES_MS = 3_000L

internal fun withdrawable(pane: PaneState, io: PaneIo, send: PendingSend): Boolean = pane.abilities.canUnqueue && !io.readOnly && pane.runState == "running" &&
    (send.state == PendingSend.State.Sending || send.state == PendingSend.State.Queued)

internal fun withdraw(pane: PaneState, io: PaneIo, send: PendingSend) {
    io.send(ClientMsg.InputUnqueue(pane.id, send.id))
    pane.sends.withdrawing(send.id)
}

internal fun recallable(pane: PaneState, agent: String?, live: Boolean): Boolean = agent == "claude" && live && pane.facets.queued.isNotEmpty() && pane.desk?.keys != null

internal fun recall(pane: PaneState, io: PaneIo, now: Double) {
    if (now - pane.recalledAt < RECALL_SETTLES_MS) return
    pane.recalledAt = now
    val back = pane.sends.recalled(pane.facets.queued.size).filter { it.typedAs?.startsWith(BRACKETED_PASTE) == true }
    pane.mirror.returning(back.mapNotNull { it.typedAs })
    pane.files.putBack(back.map { it.with(PendingFile.State.Placed(it.typedAs.orEmpty())) })
    io.send(ClientMsg.InputText(pane.id, CLAUDES_UP))
}

// The last message sent that can still be had back, asked for; false where there is none.
internal fun takeBack(pane: PaneState, io: PaneIo, agent: String?, live: Boolean, now: Double): Boolean {
    val last = pane.sends.all.lastOrNull { withdrawable(pane, io, it) || it.state == PendingSend.State.Undelivered }
    when {
        last?.state == PendingSend.State.Undelivered -> {
            pane.sends.dismiss(last.id)
            pane.putBack(last)
        }

        last != null -> withdraw(pane, io, last)

        recallable(pane, agent, live) -> recall(pane, io, now)

        else -> return false
    }
    return true
}
