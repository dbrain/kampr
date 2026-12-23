package dev.kampr.shared

import dev.kampr.shared.model.ComposerMirror
import dev.kampr.shared.model.DeskLine
import dev.kampr.shared.model.keepTokensWhole
import dev.kampr.shared.wire.EditKeys
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private val KEYS = EditKeys(back = "\u007f", left = "\u001b[D", right = "\u001b[C", newline = "\n")
private const val BACK = "\u007f"
private const val LEFT = "\u001b[D"
private const val RIGHT = "\u001b[C"

private fun drawn(text: String, caret: Int = text.length) = DeskLine(text, "\u0003", caret, KEYS)

// Claude's and Codex's box: a pasted picture is one `[Image #n]` a single key takes whole (#620).
private val PICTURES = KEYS.copy(images = true)
private fun pictured(text: String, caret: Int = text.length) = DeskLine(text, "\u0003", caret, PICTURES)
private const val LINE = "look [Image #1] here"

// A mirror that has heard the pane's box drawn and holding `pane`, with the reply box in step.
private fun inStep(pane: String = ""): ComposerMirror = ComposerMirror().also { it.heard(drawn(pane), box = pane, now = 0) }

// The same, on a node that paces a reply's writes (#666).
private fun pacedInStep(): ComposerMirror = ComposerMirror().also { it.heard(DeskLine("", "\u0003", 0, KEYS.copy(paced = true)), box = "", now = 0) }

class ComposerMirrorTest {
    private data class Edit(val name: String, val pane: String, val caret: Int, val after: String, val keys: List<String>)

    // Every edit to the reply box is the fewest measured keys that make the pane's box the same
    // line: typed text lands at the caret, one `\x7f` takes one character, and the arrows walk the
    // pane's caret to where the edit is before it is made.
    @Test
    fun anEditToTheReplyBoxIsTheKeysThatMakeThePanesBoxTheSameLine() {
        listOf(
            Edit("typing at the end", "push", 4, "push the", listOf(" the")),
            Edit("deleting at the end", "push the", 8, "push th", listOf(BACK)),
            Edit("a word in the middle", "push branch", 11, "push the branch", listOf(LEFT.repeat(6), "the ")),
            Edit("a word out of the middle", "push the branch", 15, "push branch", listOf(LEFT.repeat(6), BACK.repeat(4))),
            Edit("a caret left at the front", "push", 0, "git push", listOf("git ")),
            Edit("a caret left behind the edit", "push the", 0, "push the branch", listOf(RIGHT.repeat(8), " branch")),
            Edit("a replaced word", "push main", 9, "push dev", listOf(BACK.repeat(4), "dev")),
            Edit("a line broken in two", "push it", 7, "push it\nnow", listOf("\n", "now")),
        ).forEach { edit ->
            val mirror = ComposerMirror()
            mirror.heard(drawn(edit.pane, edit.caret), box = edit.pane, now = 0)
            assertEquals(edit.keys, mirror.typed(edit.pane, edit.after, live = true, now = 10), edit.name)
        }
    }

    // A pane typed into at the desk fills the reply box as it is typed — it is the same line — and
    // that is a read: nothing is sent to be told it.
    @Test
    fun whatTheDeskTypesFillsAReplyBoxThatWasInStep() {
        val mirror = inStep()
        assertEquals("push the branch", mirror.heard(drawn("push the branch"), box = "", now = 10))
        assertEquals("", mirror.heard(drawn(""), box = "push the branch", now = 20))
    }

    // **Whoever typed last wins.** Words typed into the reply box and not yet sent to the pane
    // outlast a line the desk changed while they were being typed, and that line becomes what the
    // box's words are typed over. Words left unsent for longer than that lose to the desk's newer line.
    @Test
    fun whoeverTypedLastWins() {
        val mirror = inStep("push")
        mirror.edited(now = 5_000)
        assertNull(mirror.heard(drawn("push it"), box = "push the", now = 5_100), "the desk overwrote words still being typed")
        assertEquals(listOf(BACK.repeat(2), "the"), mirror.flush("push the", live = true, now = 5_200))

        val stale = inStep("push")
        stale.edited(now = 0)
        assertEquals("push it", stale.heard(drawn("push it"), box = "push the", now = 10_000))
    }

    // **A reading that is older than the box's own keys is not the desk.** Under load a harness
    // draws its box seconds after the keys land, past every quiet the box waits out, and a reading
    // of a line this box had since typed over put half a word back in the box, and the next keys
    // were typed over the wrong line.
    @Test
    fun aLateReadingOfALineTheBoxHasTypedOverIsNotTheDesk() {
        val halfway = inStep()
        assertEquals(listOf("ba"), halfway.flush("ba", live = true, now = 0))
        assertEquals(listOf("se "), halfway.flush("base ", live = true, now = 800))
        assertNull(halfway.heard(drawn("ba"), box = "base ", now = 4_000), "a late reading put half a word back")
        assertEquals(listOf("x"), halfway.flush("base x", live = true, now = 4_500))
    }

    // Once the box's line has come back, or its keys have had far longer than any load makes them
    // take, a reading of an older line is the desk's again.
    @Test
    fun anOlderLineIsTheDesksOnceTheBoxsOwnHasComeBack() {
        val heard = inStep()
        heard.flush("ba", live = true, now = 0)
        heard.flush("base", live = true, now = 800)
        assertNull(heard.heard(drawn("base"), box = "base", now = 3_000))
        assertEquals("ba", heard.heard(drawn("ba"), box = "base", now = 6_000))

        val lost = inStep()
        lost.flush("ba", live = true, now = 0)
        lost.flush("base", live = true, now = 800)
        assertNull(lost.heard(drawn("ba"), box = "base", now = 4_000))
        assertEquals("ba", lost.settled("base", now = 60_000))
    }

    // A box holding a file's label is held on purpose, and the desk's line waits beside it.
    @Test
    fun aBoxHeldOnPurposeIsNeverOverwritten() {
        val mirror = inStep("push")
        assertNull(mirror.heard(drawn("push it"), box = "push [notes.txt]", now = 10_000, own = true))
    }

    // **A harness's wrapping is not an edit** (#564, #662). Claude draws nothing for the space it
    // wrapped at and a reading can glue two words together, and another harness cuts a word
    // across rows; either way the words are the box's own, and the box keeps its line and stays
    // in step with it.
    @Test
    fun aReadingThatDiffersOnlyInItsSpacesIsTheBoxsOwnLine() {
        for (read in listOf("theold mill", "the ol d mill", "the old\nmill")) {
            val mirror = inStep()
            mirror.typed("", "the old mill", live = true, now = 0)
            assertNull(mirror.heard(drawn(read), box = "the old mill", now = 5_000), read)
            assertNull(mirror.settled(box = "the old mill", now = 6_000), read)
            assertEquals(listOf("!"), mirror.typed("the old mill", "the old mill!", live = true, now = 6_100), read)
            assertEquals(listOf("\r"), mirror.submit("the old mill!", now = 6_200), read)
        }
    }

    // The pane's caret is found in the box's own line by the characters either side of it, so an
    // edit made after a reflowed reading walks to the right place.
    @Test
    fun theCaretOfAReflowedReadingLandsInTheBoxsOwnLine() {
        val mirror = inStep()
        mirror.typed("", "the old mill", live = true, now = 0)
        mirror.heard(drawn("theold mill", caret = 3), box = "the old mill", now = 5_000)
        assertEquals(3, mirror.at)
    }

    // **The box is typed into the pane once it has been quiet**, not a key at a time: `flush` is
    // the one write for every edit since the last, and nothing for a box the pane already holds.
    @Test
    fun aFlushIsOneWriteForEveryEditSinceTheLast() {
        val mirror = inStep("push")
        assertNull(mirror.flush("push", live = true, now = 10))
        assertEquals(listOf(" the branch"), mirror.flush("push the branch", live = true, now = 20))
        assertNull(mirror.flush("push the branch", live = true, now = 30))
        assertNull(inStep().flush("p", live = false, now = 10), "typed while not live")
    }

    // **No loops.** The box's own keys come back as the pane's line a few frames later, a keystroke
    // or two behind the box. Taking that up would put the box back to where it was a moment ago
    // while the operator is still typing.
    @Test
    fun theReplyBoxsOwnKeysComingBackAreNotTakenUpAsTheDesksLine() {
        val mirror = inStep()
        mirror.typed("", "p", live = true, now = 0)
        mirror.typed("p", "pu", live = true, now = 50)
        mirror.typed("pu", "pus", live = true, now = 100)
        assertNull(mirror.heard(drawn("pu"), box = "pus", now = 150), "an echo two keys behind was adopted")
        assertNull(mirror.heard(drawn("pus"), box = "pus", now = 200))
        assertEquals(listOf("h"), mirror.typed("pus", "push", live = true, now = 250))
    }

    // A line that stops agreeing once the box has gone quiet is somebody at the desk, and it is
    // theirs to have: the reply box takes it up.
    @Test
    fun aLineTheDeskChangedWhileTheBoxWasQuietIsTakenUpOnceTheEchoesHaveSettled() {
        val mirror = inStep()
        mirror.typed("", "push", live = true, now = 0)
        assertNull(mirror.heard(drawn("push it"), box = "push", now = 100))
        assertNull(mirror.settled(box = "push", now = 200))
        assertEquals("push it", mirror.settled(box = "push", now = 5_000))
    }

    // **Rule 3.** A box that is not drawn, a harness nobody measured keys for, a dropped socket and a
    // question standing on the pane are all a pane that is not taking a line: an edit then stays in
    // the reply box and nothing is typed.
    @Test
    fun nothingIsTypedIntoABoxThatIsNotTakingALine() {
        val gone = inStep().also { it.heard(null, box = "", now = 10) }
        assertNull(gone.typed("", "p", live = true, now = 20), "typed into a box that is not drawn")

        val unmeasured = ComposerMirror().also { it.heard(DeskLine("", null, 0, null), box = "", now = 0) }
        assertNull(unmeasured.typed("", "p", live = true, now = 10), "typed with keys nobody measured")

        assertNull(inStep().typed("", "p", live = false, now = 10), "typed while not live")
    }

    // **A paste is typed, not held** (#666): a harness draws a placeholder for a write longer than
    // it types (#564), so a long paste goes as pieces the node paces, every line its own run of
    // them, and the box stays the pane's line, with nothing left for the send but the Enter.
    @Test
    fun aLongPasteIsTypedInPiecesAndTheSendIsOnlyTheEnter() {
        val first = "a".repeat(ComposerMirror.PIECE * 2 + 10)
        val second = "b".repeat(ComposerMirror.PIECE - 1)
        val paste = "look\n$first\n$second"
        val mirror = pacedInStep()
        val keys = mirror.typed("", paste, live = true, now = 0)!!
        assertEquals(
            listOf("look", "\n", "a".repeat(ComposerMirror.PIECE), "a".repeat(ComposerMirror.PIECE), "a".repeat(10), "\n", second),
            keys,
        )
        assertEquals(listOf("\r"), mirror.submit(paste, now = 10))
    }

    // The pane takes the paste in at the node's pace, so its line reads short of the box until the
    // last piece is in, and a reading taken before then is the paste still arriving, not the desk.
    @Test
    fun aPasteStillArrivingIsNotTakenForTheDesksLine() {
        val paste = "x".repeat(6_000)
        val mirror = pacedInStep()
        mirror.typed("", paste, live = true, now = 0)
        val partway = ComposerMirror.QUIET + 1_000
        assertNull(mirror.heard(drawn("x".repeat(2_000)), box = paste, now = partway))
        assertNull(mirror.settled(box = paste, now = partway + 100))
        assertNull(mirror.heard(drawn(paste), box = paste, now = 5_000))
    }

    // **A box taller than the harness lets it grow scrolls** (#666), and the pane's reading is the
    // last of its words, a newline at the cut sometimes read as a space. That is the box's own line
    // seen through its window, not the desk emptying the front of it.
    @Test
    fun aBoxScrolledPastItsTopIsStillTheBoxsLine() {
        val paste = (0 until 6).joinToString("\n") { "$it:" + "the quick brown fox ".repeat(30) }
        val mirror = pacedInStep()
        mirror.typed("", paste, live = true, now = 0)
        val seen = paste.substring(paste.length - 1_300).replace('\n', ' ')
        val after = 10_000L
        assertNull(mirror.heard(DeskLine(seen, "\u0003", seen.length, KEYS.copy(paced = true)), box = paste, now = after))
        assertNull(mirror.settled(box = paste, now = after + 100))
        assertEquals(listOf("\r"), mirror.submit(paste, now = after + 200))
    }

    // The reading drops a space at the end of the line, and the pane's caret standing on it reads as
    // the end. That is the box's line with a space not drawn, not a box scrolled past its top: the
    // next words go after the space, or the pane's line glues them to the word before it.
    @Test
    fun aTrailingSpaceTheReadingDropsIsStillInThePanesBox() {
        val mirror = inStep()
        mirror.typed("", "of sub ", live = true, now = 0)
        mirror.typed("of sub ", "of sub.com ", live = true, now = 2_000)
        assertNull(mirror.heard(drawn("of sub.com"), box = "of sub.com ", now = 5_000))
        assertEquals(listOf(RIGHT, "so I"), mirror.typed("of sub.com ", "of sub.com so I", live = true, now = 6_000))
    }

    // A box that went its own way sends its words in the same pieces.
    @Test
    fun aLongReplyOutOfStepIsSentInPieces() {
        val reply = "y".repeat(ComposerMirror.PIECE + 5)
        val mirror = pacedInStep().also { it.heard(DeskLine("x", "\u0003", 1, KEYS.copy(paced = true)), box = "mine", now = 0) }
        assertEquals(listOf(BACK, "y".repeat(ComposerMirror.PIECE), "y".repeat(5), "\r"), mirror.submit(reply, now = 10))
    }

    // A node from before the pacing writes the pieces back to back, which a harness draws as the
    // placeholder they are cut to avoid: there a paste is held for the send and goes whole.
    @Test
    fun aPasteToANodeThatDoesNotPaceIsHeldForTheSend() {
        val long = "x".repeat(ComposerMirror.BURST + 1)
        val mirror = inStep()
        assertNull(mirror.typed("", long, live = true, now = 0))
        assertEquals(listOf(long, "\r"), mirror.submit(long, now = 10))
    }

    // **The send is the Enter the line was waiting for.** A box in step with the pane's already
    // holds every word, so sending them again would submit the line twice over.
    @Test
    fun sendingALineThePaneAlreadyHoldsIsOnlyTheEnter() {
        val mirror = inStep()
        mirror.typed("", "push", live = true, now = 0)
        assertEquals(listOf("\r"), mirror.submit("push", now = 10))
    }

    // A box that went its own way is sent the way it always was when the pane's box is empty, and
    // otherwise the pane's line is taken back one measured character at a time first — never with
    // a clearing key, which is `ctrl+c` on Claude and an exit on an empty one.
    @Test
    fun aReplyBoxOutOfStepReplacesThePanesLineWithTheKeysThatEditIt() {
        assertEquals(listOf("mine", "\r"), ComposerMirror().submit("mine", now = 0))

        val held = ComposerMirror().also { it.heard(drawn("push", caret = 1), box = "a reply", now = 0) }
        assertEquals(listOf(RIGHT.repeat(3), BACK.repeat(4), "a reply", "\r"), held.submit("a reply", now = 10))
    }

    // **A box the node cannot see for a moment still holds what this one typed into it.** Claude
    // repaints with its caret off the box (#552), and a send in that gap typed the whole line again
    // after the copy already in the pane.
    @Test
    fun sendingWhileThePanesBoxCannotBeSeenIsStillOnlyTheEnter() {
        val mirror = inStep()
        mirror.typed("", "push", live = true, now = 0)
        mirror.heard(null, box = "push", now = 50)
        assertEquals(listOf("\r"), mirror.submit("push", now = 60))
    }

    // **A reading of a box that has since gone is not the pane's line.** Claude can still be drawing
    // the sent line when the send's own keys are settling, and then lose its box for a few frames
    // as the turn starts. That reading, adopted once the quiet ended, put the sent words back in the
    // reply box; the box drawn again is published again, and that one is taken up.
    @Test
    fun aReadingOfTheSentLineFromABoxSinceGoneIsNotPutBack() {
        val mirror = inStep()
        mirror.typed("", "any gaps", live = true, now = 0)
        assertEquals(listOf("\r"), mirror.submit("any gaps", now = 100))
        assertNull(mirror.heard(drawn("any gaps"), box = "", now = 150))
        assertNull(mirror.heard(null, box = "", now = 200))
        assertNull(mirror.settled(box = "", now = 5_000), "the sent words came back")
        assertEquals("any gaps", mirror.heard(drawn("any gaps"), box = "", now = 6_000))
    }

    // A file goes where the reply box's caret is: the pane's caret is walked there first, and the
    // node types it at that caret. Only into a box in step that may type.
    @Test
    fun aPictureIsPlacedAtTheReplyBoxsCaret() {
        val mirror = ComposerMirror().also { it.heard(pictured("alpha gamma"), box = "alpha gamma", now = 0) }
        assertEquals(listOf(LEFT.repeat(5)), mirror.place("alpha gamma", at = 6, live = true, now = 10))
        assertEquals(emptyList(), mirror.place("alpha gamma", at = 6, live = true, now = 20))

        val words = ComposerMirror().also { it.heard(drawn("alpha gamma"), box = "alpha gamma", now = 0) }
        assertEquals(listOf(LEFT.repeat(5)), words.place("alpha gamma", at = 6, live = true, now = 10))
        assertNull(mirror.place("alpha gamma", at = 6, live = false, now = 30))
    }

    // Words not yet typed go first, so the file lands among them where the reply box shows it.
    @Test
    fun placingAFileTypesTheWordsWaitingToGoFirst() {
        val mirror = ComposerMirror().also { it.heard(pictured("alpha"), box = "alpha", now = 0) }
        assertEquals(listOf(" gamma", LEFT.repeat(5)), mirror.place("alpha gamma", at = 6, live = true, now = 10))
    }

    // The token comes back as the pane's line once the box's own keys have settled, and the box
    // takes it with the caret where the pane's is: after the picture.
    @Test
    fun thePlacedTokenIsTakenUpWithTheCaretAfterIt() {
        val mirror = ComposerMirror().also { it.heard(pictured("alpha gamma"), box = "alpha gamma", now = 0) }
        mirror.place("alpha gamma", at = 6, live = true, now = 10)
        val after = 10 + ComposerMirror.QUIET + 1
        assertEquals("alpha [Image #1]gamma", mirror.heard(pictured("alpha [Image #1]gamma", 16), box = "alpha gamma", now = after))
        assertEquals(16, mirror.at)
    }

    // One key steps over or takes the whole token, so the keys count it as one character.
    @Test
    fun theTokenIsOneKeyToTheHarness() {
        listOf(
            Edit("the token deleted whole", LINE, 15, "look  here", listOf(BACK)),
            Edit("a word after it, from before it", LINE, 5, "look [Image #1] now here", listOf(RIGHT.repeat(2), "now ")),
            Edit("a word before it, from the end", LINE, 20, " [Image #1] here", listOf(LEFT.repeat(7), BACK.repeat(4))),
        ).forEach { edit ->
            val mirror = ComposerMirror()
            mirror.heard(pictured(edit.pane, edit.caret), box = edit.pane, now = 0)
            assertEquals(edit.keys, mirror.typed(edit.pane, edit.after, live = true, now = 10), edit.name)
        }
    }

    // The reply box treats a token the way the harness does: an edit that cuts into one takes it
    // whole, and text typed inside one lands after it.
    @Test
    fun anEditIntoATokenTakesItWhole() {
        assertEquals("look  here" to 5, keepTokensWhole(LINE, "look [Image #1 here"))
        assertEquals("look  here" to 5, keepTokensWhole(LINE, "look Image #1] here"))
        assertEquals("look [Image #1]X here" to 16, keepTokensWhole(LINE, "look [ImXage #1] here"))
        assertNull(keepTokensWhole(LINE, "look [Image #1] there"))
        assertNull(keepTokensWhole(LINE, " [Image #1] here"))
    }

    // A caret against a word gets a space first, so the picture is not glued to it.
    @Test
    fun aPicturePlacedAgainstAWordIsSetApartFromIt() {
        val mirror = ComposerMirror().also { it.heard(pictured("alpha gamma"), box = "alpha gamma", now = 0) }
        assertEquals(listOf(LEFT.repeat(6), " "), mirror.place("alpha gamma", at = 5, live = true, now = 10))
    }

    // **A box out of step types only where it differs.** Taking the whole line back and typing it
    // again turned a picture into its `[Image #n]` as words, and the Enter after a retyped line
    // was kept as a newline (#619).
    @Test
    fun aBoxOutOfStepKeepsThePicturesThePaneAlreadyHolds() {
        val mirror = adopted()
        assertNull(mirror.typed("look [Image #1]here", "look [Image #1]here!", live = false, now = 2_000))
        assertEquals(listOf(RIGHT.repeat(4), "!", "\r"), mirror.submit("look [Image #1]here!", now = 2_010))
    }

    // A picture the pane has lost goes back in as the file it was, not as its name.
    @Test
    fun aPictureThePaneLostIsPastedAgainNotTyped() {
        val mirror = adopted()
        mirror.edited(now = 2_990)
        assertNull(mirror.heard(pictured("look here", 9), box = "look [Image #1]here!", now = 3_000))
        assertEquals(listOf(BACK.repeat(4), PASTE, "here!", "\r"), mirror.submit("look [Image #1]here!", now = 3_010))
    }

    // A file typed as its path draws no token, so it is never the picture the next token is.
    @Test
    fun aPathPlacedBeforeAPictureIsNotTakenForIt() {
        val mirror = ComposerMirror()
        mirror.heard(pictured("look "), box = "look ", now = 0)
        mirror.placed("/p/notes.txt ")
        mirror.heard(pictured("look /p/notes.txt "), box = "look ", now = 10)
        mirror.placed(PASTE)
        mirror.heard(pictured("look /p/notes.txt [Image #1]"), box = "look /p/notes.txt ", now = 20)
        mirror.edited(now = 2_990)
        assertNull(mirror.heard(pictured("look /p/notes.txt "), box = "look /p/notes.txt [Image #1]!", now = 3_000))
        assertEquals(listOf(PASTE, "!", "\r"), mirror.submit("look /p/notes.txt [Image #1]!", now = 3_010))
    }

    // The report: words already sent stood in the reply box again. A loaded Claude draws them, whole,
    // part typed or scrolled to their end, for seconds after the send, and none of that is the desk.
    @Test
    fun theSentWordsStillDrawnInThePaneAreNotPutBackInTheReplyBox() {
        val sent = "push the branch\nthen open the pull request"
        for (read in listOf(sent, "push the bra", "open the pull request")) {
            val mirror = inStep()
            mirror.flush(sent, live = true, now = 10)
            assertEquals(listOf("\r"), mirror.submit(sent, now = 1_000), read)
            assertNull(mirror.heard(drawn(read), box = "", now = 1_100), read)
            assertNull(mirror.settled(box = "", now = 3_000), "$read: put back once the quiet was over")
            assertNull(mirror.heard(drawn("$read "), box = "", now = 5_000), "$read: put back by a later reading")
            assertNull(mirror.heard(drawn(""), box = "", now = 6_000), read)
            assertEquals(read, mirror.heard(drawn(read), box = "", now = 9_000), "$read: typed at the desk after the box emptied")
        }
    }

    // Sent before a reading of it was ever taken up, the emptied box is the same reading as the one
    // before the words, and the one between them was still waiting out the quiet.
    @Test
    fun aQuickSendWhoseBoxIsSeenToEmptyIsNotPutBack() {
        val mirror = inStep()
        mirror.submit("yes", now = 10)
        assertNull(mirror.heard(drawn("yes"), box = "", now = 100))
        assertNull(mirror.heard(drawn(""), box = "", now = 400))
        assertNull(mirror.settled(box = "", now = 2_000), "the sent words came back")
    }

    @Test
    fun sentWordsThePaneNeverLetGoOfAreShownAgain() {
        val mirror = inStep()
        mirror.flush("push", live = true, now = 10)
        mirror.submit("push", now = 1_000)
        assertNull(mirror.heard(drawn("push"), box = "", now = 1_100))
        assertEquals("push", mirror.settled(box = "", now = 17_000))
    }

    // Codex numbers from 1 again once its line holds no picture (#620), so a token the pane's own
    // keyboard pasted after the line was sent or cleared is not the file this box placed before.
    @Test
    fun aTokenNumberUsedAgainAfterTheLineEmptiedIsNotTheOldPicture() {
        val mirror = adopted()
        mirror.heard(pictured(""), box = "look [Image #1]here", now = 3_000)
        mirror.heard(pictured("[Image #1]"), box = "", now = 6_000)
        mirror.edited(now = 8_990)
        assertNull(mirror.heard(pictured(""), box = "[Image #1]!", now = 9_000))
        assertEquals(listOf("[Image #1]!", "\r"), mirror.submit("[Image #1]!", now = 9_010))
    }
}

private const val PASTE = "\u001b[200~/p/shot.png\u001b[201~"

// A Claude box that held `look here`, had a picture placed after `look ` and took the token back.
private fun adopted(): ComposerMirror = ComposerMirror().also {
    it.heard(pictured("look here"), box = "look here", now = 0)
    it.place("look here", at = 5, live = true, now = 10)
    it.placed(PASTE)
    it.heard(pictured("look [Image #1]here", 15), box = "look here", now = 10 + ComposerMirror.QUIET + 1)
}
