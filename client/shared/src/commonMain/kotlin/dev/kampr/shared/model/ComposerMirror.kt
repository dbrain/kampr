package dev.kampr.shared.model

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.wire.EditKeys
import kotlin.time.TimeSource

// The reply box and the pane's own box, kept as one line, and whoever typed last wins it.
//
// `line` is what the pane's box holds as far as this box knows — the words this box typed there,
// or the desk's newer line — and `caret` is where the pane's caret is in it. The box's edits go to
// the pane together once it has been quiet (`flush`), each as the keys that turn `line` into the
// box. A reading whose words are `line`'s, spaced differently, is the harness wrapping the
// box's own line (#564, #662) and changes nothing; any other reading is the desk typing, and is
// taken up unless this box was written in more recently.
//
// Every key here follows a press in the box, and taking up the desk's line is a read (rule 3).
class ComposerMirror(clock: TimeSource = TimeSource.Monotonic) {
    // A member, never a top-level property: on Kotlin/Wasm one top-level initialiser in this file
    // moves the class's Compose `$stable` into the file's lazy initialiser, which the `$stable`
    // getter does not run, so the reply box's first composition and its next read it differently
    // and misread their slots (BrowserComposerFirstFrameTest).
    private val origin = clock.markNow()
    private var line: String? = null
    private var caret = 0
    private var keys: EditKeys? = null

    // A reading with no box is a pane that cannot be read this moment, not one that has forgotten
    // what was typed into it: Claude repaints with its caret off the box (#552).
    private var measured: EditKeys? = null
    private var quietUntil = 0L
    private var editedAt = -HOLD
    private var unheard by mutableStateOf<DeskLine?>(null)

    // The lines this box has typed over since its own last came back. A reading of one is the pane
    // drawing late, however long after the quiet it arrives: under load Claude drew a line typed
    // over seconds before, and taken for the desk it put half a word back.
    private val passed = ArrayDeque<String>()
    private var passedAt = 0L

    // What the last send submitted, until the pane's box is seen without it. Claude under load draws
    // the words for seconds after their Enter, and taken for the desk they stood in the box again.
    private var sent: String? = null
    private var sentAt = 0L

    // A desk line held back until the box's own keys have come back: the only time there is
    // anything for the box to look at again.
    val waiting: Boolean get() = unheard != null

    // The reading `line` was last taken from. A reply box built again (a look at the terminal or
    // at another pane) hears the pane's last reading once more, and one already taken is older
    // than every key typed since: taken again, it read as the desk emptying the box.
    private var taken: DeskLine? = null

    // What each `[Image #n]` this box placed was pasted as, so a send that has to type one again
    // pastes the file rather than typing its name. Learned when the token comes back as the line.
    private val placing = mutableStateListOf<String>()
    private val pictures = mutableStateMapOf<String, String>()

    // The same for a queue asked back of the harness, which draws all of it at once or none of it.
    private val returning = mutableStateListOf<String>()

    val pasted: Set<String> get() = pictures.values.toSet() + placing + returning

    fun tokenOf(pasted: String): String? = pictures.entries.firstOrNull { it.value == pasted }?.key

    fun awaits(pasted: String): Boolean = images && pasted in placing

    fun returning(pasted: List<String>) {
        returning.clear()
        returning += pasted
    }

    val at: Int get() = caret

    val images: Boolean get() = (keys ?: measured)?.images == true

    // What the box should now hold, or null to leave it alone.
    // What the box should now hold, or null to leave it alone. `own` is a box held apart on purpose
    // (it carries a file's label), which the desk's line never replaces.
    fun heard(desk: DeskLine?, box: String, now: Long = elapsed(), own: Boolean = false): String? {
        keys = desk?.keys
        desk?.keys?.let { measured = it }
        // The node publishes a box gone only after it stayed gone (GONE_AFTER) and publishes it
        // again when it is drawn, so a reading waiting on the quiet is of a box no longer there:
        // the send's line before its Enter landed, which taken up put the sent words back.
        if (desk == null) {
            unheard = null
            sent = null
        }
        if (desk == null || desk.keys == null) return null
        if (desk.text.isBlank()) sent = null
        if (desk == taken) {
            unheard = null
            return null
        }
        val held = line
        if (now - passedAt > STALE_AFTER || (held != null && sameWords(held, desk.text))) passed.clear()
        if (passed.any { sameWords(it, desk.text) }) {
            unheard = desk
            return null
        }
        if (stillLeaving(desk.text, now)) {
            unheard = desk
            return null
        }
        if (now < quietUntil && (held == null || !sameWords(held, desk.text))) {
            unheard = desk
            return null
        }
        unheard = null
        taken = desk
        if (held != null && scrolled(held, desk.text)) {
            caret = (held.length - (desk.text.length - (desk.caret ?: desk.text.length))).coerceIn(0, held.length)
            return null
        }
        if (held != null && sameWords(held, desk.text)) {
            caret = caretIn(held, desk)
            return null
        }
        val inStep = box == (held ?: "")
        learn(held, desk.text)
        passed.clear()
        line = desk.text
        caret = (desk.caret ?: desk.text.length).coerceIn(0, desk.text.length)
        val typing = now - editedAt < HOLD
        return desk.text.takeIf { !own && (inStep || !typing) && it != box }
    }

    fun edited(now: Long = elapsed()) {
        editedAt = now
    }

    // The keys that bring the pane's box up to the reply box, or null when there is nothing to type
    // or it may not be typed now.
    fun flush(box: String, live: Boolean, now: Long = elapsed()): List<String>? {
        val held = line ?: return null
        if (box == held) return null
        return typed(held, box, live, now)
    }

    // The desk's last line, once the box's own keys have had time to come back as the pane's.
    fun settled(box: String, now: Long = elapsed(), own: Boolean = false): String? {
        val waiting = unheard ?: return null
        if (now < quietUntil) return null
        return heard(waiting, box, now, own)
    }

    // The keys that make the pane's box read `after`, or null for an edit that stays in the box.
    fun typed(before: String, after: String, live: Boolean, now: Long = elapsed()): List<String>? {
        val keys = keys ?: return null
        if (!live || before != line) return null
        val shared = before.commonPrefixWith(after).length
        val tail = before.substring(shared).commonSuffixWith(after.substring(shared)).length
        val removed = before.length - shared - tail
        val inserted = after.substring(shared, after.length - tail)
        if (!keys.paced && inserted.length > BURST) return null
        val out = mutableListOf<String>()
        walk(keys, before, shared + removed)?.let(out::add)
        if (removed > 0) out += keys.back.repeat(steps(keys, before, shared, shared + removed))
        out += pieces(inserted, keys)
        typedOver(before, now)
        line = after
        caret = shared + inserted.length
        quietUntil = now + QUIET + arriving(inserted)
        return out
    }

    // What the send button sends: the Enter alone for a pane already holding the line, and
    // otherwise the pane's line taken back a character at a time and this one typed in its place.
    fun submit(box: String, now: Long = elapsed()): List<String> {
        val keys = keys ?: measured
        val held = line
        val out = mutableListOf<String>()
        when {
            keys == null || held == null -> out += cut(box, keys)

            held.trimEnd() == box.trimEnd() -> Unit

            box.startsWith(held) && caret == held.length -> out += retyped(box.substring(held.length), keys)

            // Only where the two differ: a whole line taken back and typed again lost the pictures
            // in it and had its Enter kept as a newline (#619).
            else -> {
                val shared = held.commonPrefixWith(box).length
                val tail = held.substring(shared).commonSuffixWith(box.substring(shared)).length
                val removed = held.length - shared - tail
                walk(keys, held, shared + removed)?.let(out::add)
                if (removed > 0) out += keys.back.repeat(steps(keys, held, shared, shared + removed))
                out += retyped(box.substring(shared, box.length - tail), keys)
            }
        }
        out += SUBMIT
        sent = box
        sentAt = now
        returning.clear()
        line = ""
        caret = 0
        quietUntil = now + QUIET + arriving(box)
        return out.filter { it.isNotEmpty() }
    }

    // The keys that put the pane's caret where a file is to land, into a box in step that may
    // type, and a space when that caret is against a word. The node types the file at the pane's
    // caret, a harness that draws a picture draws its token there (#620), and what it typed comes
    // back as the pane's line once these keys have settled.
    fun place(box: String, at: Int, live: Boolean, now: Long = elapsed()): List<String>? {
        val keys = keys ?: return null
        if (!live) return null
        val waiting = if (box == line) emptyList() else flush(box, live, now) ?: return null
        val to = IMAGE_TOKEN.findAll(box).firstOrNull { at > it.range.first && at <= it.range.last }?.let { it.range.last + 1 } ?: at
        quietUntil = now + QUIET
        returning.clear()
        val apart = " ".takeIf { to > 0 && !box[to - 1].isWhitespace() }
        return waiting + listOfNotNull(walk(keys, box, to), apart)
    }

    // What the node typed for a file this box placed. Only a picture is pasted bracketed, and only
    // a picture draws a token: the next new one the pane's line shows is that file.
    fun placed(text: String) {
        if (text.startsWith(BRACKETED_PASTE)) placing += text
    }

    private fun stillLeaving(read: String, now: Long): Boolean {
        val words = sent ?: return false
        val leaving = now - sentAt <= STALE_AFTER + arriving(words) &&
            read.isNotBlank() &&
            (solid(words).startsWith(solid(read)) || scrolled(words, read))
        if (!leaving) sent = null
        return leaving
    }

    private fun typedOver(before: String, now: Long) {
        if (passed.lastOrNull() != before) passed.addLast(before)
        if (passed.size > PASSED_KEPT) passed.removeFirst()
        passedAt = now
    }

    private fun learn(before: String?, after: String) {
        if (after.isBlank()) pictures.clear()
        if (placing.isEmpty() && returning.isEmpty()) return
        val had = before?.let { IMAGE_TOKEN.findAll(it).map { token -> token.value }.toSet() }.orEmpty()
        val drawn = IMAGE_TOKEN.findAll(after).map { it.value }.filter { it !in had }.toList()
        if (returning.isNotEmpty() && drawn.isNotEmpty()) {
            if (drawn.size == returning.size) drawn.zip(returning).forEach { (token, pasted) -> pictures[token] = pasted }
            returning.clear()
            return
        }
        drawn.forEach { token -> placing.removeFirstOrNull()?.let { pictures[token] = it } }
    }

    private fun retyped(text: String, keys: EditKeys): List<String> {
        val out = mutableListOf<String>()
        var at = 0
        for (token in IMAGE_TOKEN.findAll(text)) {
            val pasted = pictures[token.value] ?: continue
            out += cut(text.substring(at, token.range.first), keys)
            out += pasted
            at = token.range.last + 1
        }
        out += cut(text.substring(at), keys)
        return out
    }

    private fun elapsed(): Long = origin.elapsedNow().inWholeMilliseconds

    private fun walk(keys: EditKeys, text: String, to: Int): String? {
        val by = steps(keys, text, minOf(caret, to), maxOf(caret, to))
        val left = to < caret
        caret = to
        return when {
            by == 0 -> null
            left -> keys.left.repeat(by)
            else -> keys.right.repeat(by)
        }
    }

    // A newline goes as its own write: it was measured alone (#564), and inside a burst Codex
    // took it for the end of the message.
    private fun pieces(inserted: String, keys: EditKeys): List<String> = inserted.split('\n').flatMapIndexed { at, piece ->
        listOfNotNull(keys.newline.takeIf { at > 0 }) + cut(piece, keys)
    }

    // Never between the two halves of a surrogate pair, which would be two writes of invalid text.
    // A node that does not pace them writes the pieces back to back, which is the paste they are
    // cut to avoid, so a box reaching one keeps its words whole.
    private fun cut(text: String, keys: EditKeys?): List<String> {
        if (keys?.paced != true) return listOfNotNull(text.takeIf { it.isNotEmpty() })
        val out = mutableListOf<String>()
        var at = 0
        while (at < text.length) {
            var end = minOf(at + PIECE, text.length)
            if (end < text.length && text[end - 1].isHighSurrogate()) end--
            out += text.substring(at, end)
            at = end
        }
        return out
    }

    // A box taller than the harness lets it grow scrolls, and the pane reads only its last words,
    // a newline at the cut sometimes read as a space (#666).
    // Words, not length: a reading short only of a space Claude does not draw at the end of the line
    // is the whole box, and its caret stands on that space.
    private fun scrolled(held: String, read: String): Boolean {
        val seen = words(read)
        val all = words(held)
        return seen.isNotEmpty() && seen != all && all.endsWith(seen)
    }

    private fun words(text: String): String = text.split(WHITESPACE).filter { it.isNotEmpty() }.joinToString(" ")

    // A harness draws nothing for the space it wrapped at, and some cut a word across rows, so
    // only what is not space says whether two readings hold the same words.
    private fun sameWords(a: String, b: String): Boolean = solid(a) == solid(b)

    private fun solid(text: String): String = text.filterNot { it.isWhitespace() }

    // The pane's caret, read off a reading spaced differently from `held`: after as many
    // characters that are not space, and as many spaces after them as both have.
    private fun caretIn(held: String, desk: DeskLine): Int {
        val at = (desk.caret ?: desk.text.length).coerceIn(0, desk.text.length)
        val before = desk.text.take(at)
        val solid = before.count { !it.isWhitespace() }
        var seen = 0
        var to = 0
        while (to < held.length && seen < solid) {
            if (!held[to].isWhitespace()) seen++
            to++
        }
        val spaced = before.length - before.trimEnd().length
        var spaces = 0
        while (spaces < spaced && to < held.length && held[to].isWhitespace()) {
            to++
            spaces++
        }
        return to
    }

    // How long the node takes to type `text` at its pace, which the pane's readings lag behind.
    private fun arriving(text: String): Long = text.encodeToByteArray().size * 1_000L / REPLY_BYTES_PER_SEC

    companion object {
        // The longest single write measured to land as typing on all three harnesses; 1500 came
        // back as a `[Pasted text]` placeholder on Claude and Codex (#564). Only a node that paces
        // a reply's writes (#666) is typed a longer paste.
        const val BURST = 800

        // The writes a reply is cut into: back to back, two of them drew a paste placeholder on
        // Claude and Codex, and at the node's pace none did (#666).
        const val PIECE = 400

        // kampr-core's `REPLY_BYTES_PER_SEC`, the pace the node types a reply's pieces at.
        private const val REPLY_BYTES_PER_SEC = 2_000L

        // Past the slowest keystroke-to-reading measured through a real node (#566), so the
        // box's own keys have come back before a line that disagrees is taken for the desk's.
        const val QUIET = 1_200L

        // How long the box is quiet before its words are typed into the pane.
        const val SYNC_AFTER = 700L

        // How long words typed here outlast a line the desk changed: past the quiet before they
        // go and the time they take to come back.
        const val HOLD = SYNC_AFTER + QUIET

        // Far past any reading seen under load: keys this late are taken to have been lost, and the
        // desk's line is believed again.
        private const val STALE_AFTER = 15_000L

        private const val PASSED_KEPT = 16

        private const val SUBMIT = "\r"

        private val WHITESPACE = Regex("\\s+")
    }
}
