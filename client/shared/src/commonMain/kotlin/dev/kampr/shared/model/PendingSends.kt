package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.mutableStateListOf
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.Turn
import kotlin.random.Random

// How long a sent reply may go without its record before it is flagged. Generous on purpose: a
// harness's first record of a session is written only after it has finished starting and taken the
// prompt up, and a reply to a pane that is still booting is exactly the one this card is for.
const val UNSEEN_AFTER_MS = 45_000L

@Immutable
class PendingSend(
    val id: String,
    val text: String,
    val state: State,
    val at: Double,
    internal val key: String,
    internal val known: Set<String>,
    internal val queuedBefore: Int,
    // The replies already on the pane when the harness said it took this one: any other is the
    // answer to it, which retires a send whose own record never matches (a slash command's).
    internal val replies: Set<String> = emptySet(),
    val why: String? = null,
    // The reply as it stood in the box, and the files its labels and tokens stand for.
    val words: String = text,
    val files: List<PendingFile> = emptyList(),
) {
    // `Queued` is a source's own word that it holds the message and may not have read it;
    // `Withdrawing` is one asked back for, which it may yet read, and `Kept` one it would not give
    // back. A reply to what came before it may still be on its way, so only its record retires it.
    enum class State { Sending, Queued, Withdrawing, Kept, Undelivered, Unseen, Delivered }

    internal fun with(state: State, replies: Set<String> = this.replies, why: String? = null) = PendingSend(id, text, state, at, key, known, queuedBefore, replies, why, words, files)

    internal fun with(files: List<PendingFile>) = PendingSend(id, text, state, at, key, known, queuedBefore, replies, why, words, files)
}

// Replies this client has sent and the harness has not yet been seen to take, held on the pane
// beside the draft so a glance at the terminal does not lose them.
//
// **A record retires one send, once.** Two identical replies are two records, so each record is
// spent on the oldest send it matches and never again, and a record already in the transcript when
// the send went is never one of them.
class PendingSends {
    private val sends = mutableStateListOf<PendingSend>()

    // A send retired by a queued entry is still owed its record, and that record must not be taken
    // for a later identical send.
    private val owed = mutableListOf<PendingSend>()
    private val spent = mutableSetOf<String>()
    private val unclaimed = mutableMapOf<String, List<String>>()

    val all: List<PendingSend> get() = sends

    fun sent(
        text: String,
        turns: List<Turn>,
        queued: List<Queued>,
        delivered: Boolean,
        at: Double,
        id: String = newSendId(),
        words: String = text,
        files: List<PendingFile> = emptyList(),
    ): PendingSend {
        val send = fresh(id, text, turns, queued, delivered, at, words, files)
        sends += send
        trim()
        return send
    }

    fun resent(id: String, turns: List<Turn>, queued: List<Queued>, delivered: Boolean, at: Double) {
        val index = sends.indexOfFirst { it.id == id }
        if (index >= 0) sends[index] = fresh(id, sends[index].text, turns, queued, delivered, at, sends[index].words, sends[index].files)
    }

    fun unseen(id: String) {
        val at = sends.indexOfFirst { it.id == id && (it.state == PendingSend.State.Sending || it.state == PendingSend.State.Queued) }
        if (at >= 0) sends[at] = sends[at].with(PendingSend.State.Unseen)
    }

    fun withdrawing(id: String) = move(id) { it.with(PendingSend.State.Withdrawing) }

    fun unwithdrawn(id: String, why: String) = move(id) { if (it.state == PendingSend.State.Withdrawing) it.with(PendingSend.State.Queued, why = why) else it }

    // `convo.input`. A message this client asked back for and now has.
    fun stands(id: String, state: String, why: String?, turns: List<Turn>): PendingSend? {
        val send = sends.firstOrNull { it.id == id } ?: return null
        when (state) {
            "queued" -> if (send.state == PendingSend.State.Sending || send.state == PendingSend.State.Unseen) move(id) { it.with(PendingSend.State.Queued) }

            "refused" -> move(id) { it.with(PendingSend.State.Undelivered, why = why) }

            // What a box did not say (`unconfirmed`) leaves the send as it stands.
            "submitted" -> if (send.state in ON_ITS_WAY) move(id) { it.with(PendingSend.State.Delivered, replies = repliesIn(turns)) }

            "kept" -> move(id) { it.with(PendingSend.State.Kept, why = why) }

            "done" -> dismiss(id)

            "withdrawn" -> {
                dismiss(id)
                return send.takeIf { it.state == PendingSend.State.Withdrawing }
            }
        }
        return null
    }

    private fun move(id: String, to: (PendingSend) -> PendingSend) {
        val at = sends.indexOfFirst { it.id == id }
        if (at >= 0) sends[at] = to(sends[at])
    }

    // The harness saying it took a prompt (`convo.heard`). Its record still retires the send, so a
    // delivered one stays until then — drawn as the operator's turn rather than as a send.
    fun acknowledged(text: String, turns: List<Turn>) {
        val key = sentKey(text)
        val at = sends.indexOfFirst { it.key == key && it.state != PendingSend.State.Delivered }
        if (at >= 0) sends[at] = sends[at].with(PendingSend.State.Delivered, replies = repliesIn(turns))
    }

    fun said(id: String, ok: Boolean, why: String?) {
        val at = sends.indexOfFirst { it.id == id }
        if (at < 0) return
        sends[at] = if (ok) sends[at].with(PendingSend.State.Delivered) else sends[at].with(PendingSend.State.Undelivered, why = why)
    }

    fun refused(why: String) = onTheirWay { it.with(PendingSend.State.Undelivered, why = why) }

    fun dropped() = onTheirWay { it.with(PendingSend.State.Unseen) }

    private fun onTheirWay(move: (PendingSend) -> PendingSend) {
        for (at in sends.indices) if (sends[at].state == PendingSend.State.Sending) sends[at] = move(sends[at])
    }

    fun expired(id: String) {
        sends.removeAll { it.id == id && (it.state == PendingSend.State.Delivered || it.state == PendingSend.State.Kept) }
    }

    fun dismiss(id: String) {
        sends.removeAll { it.id == id }
    }

    // The harness gave its whole queue back, so no record is owed for anything that was in it. The
    // files it carried, in order, where all of that queue was sent from here.
    fun recalled(queued: Int = 0): List<PendingFile> {
        val back = if (owed.size == queued) owed.flatMap { it.files } else emptyList()
        owed.clear()
        return back
    }

    private fun trim() {
        val held = (owed + sends).sortedBy { it.at }.flatMap { it.files }
        val kept = held.zip(withinBudget(held, MOST_GIVEN_BYTES)).filter { (file, left) -> left !== file }.associate { it.first.id to it.second }
        if (kept.isEmpty()) return
        for (list in listOf(owed, sends)) {
            for (at in list.indices) if (list[at].files.any { it.id in kept }) list[at] = list[at].with(list[at].files.map { kept[it.id] ?: it })
        }
    }

    fun heard(turns: List<Turn>, queued: List<Queued>) {
        if (sends.isEmpty() && owed.isEmpty()) {
            spent.clear()
            unclaimed.clear()
            return
        }
        for (turn in turns) {
            if (turn.role != "user" || turn.kind != null || turn.id == LIVE_TURN_ID || turn.id in spent) continue
            val key = recordedKey(turn)
            val claim = owed.firstOrNull { it.key == key && turn.id !in it.known }
                ?: sends.firstOrNull { it.key == key && turn.id !in it.known }
            if (claim == null) {
                claimParts(turn)
                continue
            }
            spent += turn.id
            owed.remove(claim)
            sends.remove(claim)
        }
        sends.removeAll { it.state == PendingSend.State.Delivered && answered(it, turns) }
        for (key in sends.map { it.key }.distinct()) {
            val waiting = queued.count { sentKey(it.text) == key } - owed.count { it.key == key }
            var taken = 0
            for (send in sends.filter { it.key == key }) {
                if (waiting - send.queuedBefore - taken <= 0) break
                taken++
                sends.remove(send)
                owed += send
            }
        }
    }

    fun read(turns: List<Turn>) {
        if (sends.isEmpty()) {
            unclaimed.clear()
            return
        }
        for (turn in turns) if (turn.role == "user" && turn.kind == null) claimParts(turn)
    }

    // muffit hands over whatever waited as one turn, its messages joined by a blank line.
    private fun claimParts(turn: Turn) {
        val waiting = sends.filter { turn.id !in it.known }.ifEmpty { return }
        var left = unclaimed[turn.id] ?: wordsOf(turn).flatMap(::paragraphs)
        for (send in waiting) {
            val words = paragraphs(send.text).ifEmpty { continue }
            val at = left.windowed(words.size).indexOf(words)
            if (at < 0) continue
            left = left.take(at) + left.drop(at + words.size)
            unclaimed[turn.id] = left
            sends.remove(send)
        }
    }

    private fun fresh(
        id: String,
        text: String,
        turns: List<Turn>,
        queued: List<Queued>,
        delivered: Boolean,
        at: Double,
        words: String,
        files: List<PendingFile>,
    ): PendingSend {
        val key = sentKey(text)
        return PendingSend(
            id = id,
            text = text,
            state = if (delivered) PendingSend.State.Sending else PendingSend.State.Undelivered,
            at = at,
            key = key,
            known = turns.filter { it.role == "user" }.mapTo(HashSet()) { it.id },
            queuedBefore = queued.count { sentKey(it.text) == key },
            words = words,
            files = files,
        )
    }
}

private val ON_ITS_WAY = setOf(PendingSend.State.Sending, PendingSend.State.Queued, PendingSend.State.Unseen)

// Also the message's id on the wire, on a whole message or on the Enter that submits it.
fun newSendId(): String = Random.nextLong().toULong().toString(36)

// After the last reply it knew of, so a page of older turns paged in above is not the answer.
private fun answered(send: PendingSend, turns: List<Turn>): Boolean {
    val since = turns.indexOfLast { it.id in send.replies }
    return turns.drop(since + 1).any { it.role != "user" && it.id != LIVE_TURN_ID && it.id !in send.replies }
}

private fun repliesIn(turns: List<Turn>): Set<String> = turns.filter { it.role != "user" && it.id != LIVE_TURN_ID }.mapTo(HashSet()) { it.id }

private const val BRACKETED_CLOSE = "\u001b[201~"
private val IMAGE_MARKER = Regex("""^\[Image #\d+]$""")
private val MUFFIT_LABEL = Regex("""\[image \d+: [^\]]*]""")

// What a reply and its record have in common. The node lifts a picture's path out of a muffit
// reply and leaves `[image n: file]` where it stood, Claude writes an image it took from a path as
// `[Image #n]`, and a harness keeps or drops a trailing newline as it likes — so all of that goes,
// and what is left is the words, with their spacing collapsed.
fun sentKey(text: String): String = text
    .replace(MUFFIT_LABEL, " ")
    .replace(BRACKETED_PASTE, " ")
    .replace(BRACKETED_CLOSE, " ")
    .split(' ', '\t', '\n', '\r')
    .filter { it.isNotEmpty() && "/pastes/" !in it && !IMAGE_MARKER.matches(it) }
    .joinToString(" ")

private fun recordedKey(turn: Turn): String = sentKey(wordsOf(turn).joinToString(" "))

private fun wordsOf(turn: Turn): List<String> = turn.blocks.filterIsInstance<Block.Md>().filter { it.att == null }.map { it.text }

private val BLANK_LINE = Regex("""\n[ \t\r]*\n""")

private fun paragraphs(text: String): List<String> = text.split(BLANK_LINE).map(::sentKey).filter { it.isNotEmpty() }
