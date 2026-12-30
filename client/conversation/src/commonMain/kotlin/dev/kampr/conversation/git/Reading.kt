package dev.kampr.conversation.git

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import dev.kampr.conversation.diff.PatchRow
import dev.kampr.shared.model.newSendId
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewKey
import dev.kampr.shared.ui.LocalPlaceMemory
import dev.kampr.shared.ui.RepoDesk
import dev.kampr.shared.wire.GitOp

class Writing(val entry: String, val comment: ReviewComment) {
    val words = TextFieldState(comment.said)
}

// What a reader of the diffs has in hand: what is folded, picked and being written. Kept with the
// place, so opening a file and coming back loses none of it.
@Stable
class Hand {
    val picking = Picking()
    var ignoreSpace by mutableStateOf(false)
    var writing by mutableStateOf<Writing?>(null)
    val folds = mutableStateMapOf<String, Boolean>()
}

@Composable
fun rememberHand(): Hand = rememberInPlace("git-hand") { Hand() }

@Composable
fun <T : Any> rememberInPlace(key: String, make: () -> T): T {
    val memory = LocalPlaceMemory.current
    return remember { memory?.recall<T>(key) ?: make().also { memory?.keep(key, it) } }
}

// `of` is the diff being read, as a comment made on it says it, and `foldedFirst` whether its files
// start put away.
@Stable
class Reading(
    val key: ReviewKey,
    val book: PatchBook,
    private val hand: Hand,
    val work: RepoWork,
    val desk: RepoDesk,
    val reviews: Boolean,
    val of: String? = null,
    private val foldedFirst: Boolean = false,
    private val onOpen: (GitEntry) -> Unit,
) {
    val picking: Picking get() = hand.picking
    var ignoreSpace: Boolean by hand::ignoreSpace
    var writing: Writing? by hand::writing
        private set
    private val folds get() = hand.folds

    val picks: Boolean get() = reviews || (of == null && work.can(GitOp.APPLY))

    private fun body(entry: GitEntry) = (book.of(entry) as? Patched.Ready)?.body

    fun viewed(entry: GitEntry): Boolean = body(entry)?.let { desk.viewed.has(key.node, key.root, entry.id, it) } == true

    fun view(entry: GitEntry, on: Boolean) {
        val body = body(entry) ?: return
        folds.remove(entry.id)
        desk.viewed.tick(key.node, key.root, entry.id, body, on)
    }

    // A file that has been read is put away until somebody opens it again.
    fun folded(entry: GitEntry): Boolean = folds[entry.id] ?: (foldedFirst || viewed(entry))

    fun fold(entry: GitEntry, on: Boolean) {
        folds[entry.id] = on
    }

    fun openFile(entry: GitEntry) = onOpen(entry)

    suspend fun openGap(entry: GitEntry, at: Int) {
        if (!book.open(entry, at)) work.note = "The rest of ${entry.path} could not be read."
    }

    fun press(spot: Spot) {
        picking.picked = picking.picked.pressed(spot.entry, spot.ref, spot.half)
    }

    fun pick(picked: Picked) {
        picking.picked = picked
    }

    fun drag(from: Spot, to: Spot) {
        picking.picked = Picked(from.entry, from.ref, to.ref, from.half)
    }

    private var lastPicked: Triple<Picked, List<PatchRow>, Set<PatchRow.Line>>? = null

    // Asked by every row on screen for the one pick there is.
    internal fun pickedLines(picked: Picked, rows: List<PatchRow>): Set<PatchRow.Line> {
        lastPicked?.let { if (it.first == picked && it.second === rows) return it.third }
        return picked.lines(rows).toSet().also { lastPicked = Triple(picked, rows, it) }
    }

    fun comment(entry: GitEntry, lines: List<PatchRow.Line>) {
        val comment = commentOn(entry.path, lines, newSendId())?.copy(of = of) ?: return
        picking.picked = null
        writing = Writing(entry.id, comment)
    }

    fun rewrite(entry: GitEntry, comment: ReviewComment) {
        writing = Writing(entry.id, comment)
    }

    fun keep() {
        val held = writing ?: return
        val said = held.words.text.toString().trim()
        if (said.isEmpty()) return
        desk.reviews.write(key, held.comment.copy(said = said))
        writing = null
    }

    fun leave() {
        writing = null
    }

    fun remove(comment: ReviewComment) = desk.reviews.remove(key, comment.id)
}
