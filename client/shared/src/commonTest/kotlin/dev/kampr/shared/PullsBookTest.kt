package dev.kampr.shared

import dev.kampr.shared.model.PullsBook
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PullNotify
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.fields
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val HUB = "01JHUB"

private fun pull(name: String, group: String = "needs", loud: Boolean = false, updated: Long = 10) = PullRequest("https://github.com/a/b/pull/$name", repo = "a/b", group = group, loud = loud, updated = updated)

private val LOUD = pull("1", loud = true)
private val MOVED = pull("2", group = "changed")

class PullsBookTest {
    private val sent = mutableListOf<ClientMsg.Manage>()
    private val prefs = MemoryPrefs()
    private var hub: String? = HUB
    private var writes = true

    private val watches = mutableListOf<ClientMsg>()

    private fun book() = PullsBook(prefs, { hub }, { writes }) { if (it is ClientMsg.Manage) sent += it else watches += it }

    private fun ok(ask: ClientMsg.Manage, pulls: Pulls? = null) = ServerMsg.Managed(ask.request.op, true, null, rid = ask.rid, pulls = pulls)

    private fun no(ask: ClientMsg.Manage, message: String?) = ServerMsg.Managed(ask.request.op, false, null, rid = ask.rid, message = message)

    private fun told(vararg rows: PullRequest) = book().apply {
        ask()
        acked(ok(sent.last(), Pulls(at = 5, prs = rows.toList())))
    }

    private fun PullsBook.urls() = pulls?.prs?.map { it.url.substringAfterLast('/') }

    @Test
    fun theListIsAskedOfTheConnectedNodeAndFreshOnlyWhenPressedFor() {
        val book = book()
        book.ask()
        book.ask(fresh = true)
        assertEquals(listOf("""{"node":"$HUB"}""", """{"node":"$HUB","mode":"fresh"}"""), sent.map { it.request.fields().toString() })
        assertEquals(listOf("prs.list"), sent.map { it.request.op }.distinct())
        assertTrue(book.waiting)
    }

    @Test
    fun theLastAnswerIsThereOnTheNextLaunchAndStandsThroughARefusal() {
        told(LOUD)
        val book = book()
        assertEquals(listOf("1"), book.urls())
        book.ask()
        assertEquals(listOf("1"), book.urls())
        book.acked(no(sent.last(), "gh is off"))
        assertEquals("gh is off", book.failed)
        assertFalse(book.waiting)
        assertEquals(listOf("1"), book.urls())
    }

    @Test
    fun aPushedListStandsWhereTheAskedForOneDoes() {
        val book = book()
        book.watch(true)
        book.watch(true)
        assertTrue(book.waiting)
        book.pushed(Pulls(prs = listOf(LOUD)))
        assertFalse(book.waiting)
        book.see(LOUD)
        book.pushed(Pulls(prs = listOf(LOUD)))
        assertEquals(listOf(LOUD.copy(loud = false)), book.pulls?.prs, "from before it was opened")
        assertEquals(listOf("1"), book().urls(), "kept for the next launch")
        book.ask(fresh = true)
        book.pushed(Pulls(prs = listOf(MOVED)))
        assertTrue(book.waiting, "the press has not been answered")
        book.dropped()
        book.watch(false)
        book.watch(true)
        assertEquals(listOf<ClientMsg>(ClientMsg.PullsWatch, ClientMsg.PullsWatch), watches, "a new socket is told again")
        hub = "01JOTHER"
        book.dropped()
        book.watch(true)
        assertNull(book.pulls)
    }

    @Test
    fun whatDidNotArriveIsSaid() {
        val cases = listOf<Pair<String, (PullsBook) -> Unit>>(
            "the connection dropped before it answered" to { it.dropped() },
            "the answer had no list in it" to { it.acked(ok(sent.last())) },
            "the answer had no list in it" to { it.acked(no(sent.last(), null)) },
        )
        for ((said, happens) in cases) {
            val book = book()
            book.ask()
            happens(book)
            assertEquals(said to false, book.failed to book.waiting)
        }
        hub = null
        sent.clear()
        val book = book()
        book.ask()
        assertEquals("this node does not list pull requests", book.failed)
        assertTrue(sent.isEmpty())
    }

    @Test
    fun anotherHubsListIsNotDrawnAsThisOnes() {
        told(LOUD)
        hub = "01JOTHER"
        val book = book()
        book.ask()
        assertNull(book.pulls)
    }

    @Test
    fun anAnswerToAnEarlierAskIsDropped() {
        val book = book()
        book.ask()
        book.ask()
        book.acked(ok(sent[0], Pulls(prs = listOf(LOUD))))
        assertNull(book.pulls)
        assertTrue(book.waiting)
        book.acked(ok(sent[1], Pulls(prs = listOf(MOVED))))
        assertEquals(listOf("2"), book.urls())
    }

    @Test
    fun anOpenedRowIsSeenAtOnceAndStaysSoUntilItMoves() {
        val book = told(LOUD, MOVED)
        book.ask()
        val underway = sent.last()
        book.see(LOUD)
        book.see(MOVED)
        assertEquals(listOf(ManageOp.PullsSeen(HUB, listOf(LOUD.url)), ManageOp.PullsSeen(HUB, listOf(MOVED.url))), sent.takeLast(2).map { it.request })
        assertEquals("""{"node":"$HUB","args":["${LOUD.url}"]}""", sent[sent.size - 2].request.fields().toString())
        assertEquals(listOf(LOUD.copy(loud = false)), book.pulls?.prs)
        book.acked(ok(underway, Pulls(prs = listOf(LOUD, MOVED))))
        assertEquals(listOf(LOUD.copy(loud = false)), book.pulls?.prs, "an answer from before it was opened")
        book.ask()
        val moved = listOf(LOUD.copy(updated = 11), MOVED.copy(updated = 11))
        book.acked(ok(sent.last(), Pulls(prs = moved)))
        assertEquals(moved, book.pulls?.prs)
    }

    @Test
    fun aMarkThatWasNotKeptComesBack() {
        val cases = listOf<Pair<String?, (PullsBook, ClientMsg.Manage) -> Unit>>(
            "read-only" to { book, ask -> book.acked(no(ask, "read-only")) },
            null to { book, _ -> book.dropped() },
        )
        for ((said, happens) in cases) {
            val book = told(LOUD)
            book.see(LOUD)
            happens(book, sent.last())
            assertEquals(said, book.unmarked)
            book.ask()
            book.acked(ok(sent.last(), Pulls(prs = listOf(LOUD))))
            assertEquals(listOf(LOUD), book.pulls?.prs)
        }
    }

    @Test
    fun aReadOnlyDeviceMarksAndSetsNothing() {
        val book = told(LOUD)
        writes = false
        sent.clear()
        book.see(LOUD)
        book.notify("a/b", PullNotify.Muted)
        assertTrue(sent.isEmpty())
        assertEquals(listOf(LOUD), book.pulls?.prs)
    }

    @Test
    fun aSettingIsSentThenKeptThenAskedAgain() {
        val book = told(LOUD)
        for ((mode, fields, kept) in listOf(
            Triple(PullNotify.Muted, """{"node":"$HUB","name":"a","mode":"muted"}""", mapOf("a" to "muted")),
            Triple(null, """{"node":"$HUB","name":"a"}""", emptyMap()),
        )) {
            book.notify("a", mode)
            assertEquals(fields, sent.last().request.fields().toString())
            assertEquals(setOf("a"), book.saving)
            book.acked(ok(sent.last()))
            assertEquals(emptySet(), book.saving)
            assertEquals(kept, book.pulls?.notify)
            assertEquals<ManageOp>(ManageOp.PullsList(HUB), sent.last().request)
        }
    }

    @Test
    fun aSettingThatWasNotKeptIsSaidAndLeavesTheListArriving() {
        val book = told()
        book.ask()
        val list = sent.last()
        book.notify("a", PullNotify.List)
        book.acked(no(sent.last(), "disk full"))
        assertEquals(mapOf("a" to "disk full"), book.unsaved)
        book.acked(ok(list, Pulls(prs = listOf(LOUD))))
        assertEquals(listOf("1"), book.urls())
        book.notify("a", PullNotify.List)
        assertEquals(emptyMap(), book.unsaved)
        book.dropped()
        assertEquals(setOf("a"), book.unsaved.keys)
        assertEquals(emptySet(), book.saving)
    }

    @Test
    fun onlyTheLastOfTwoQuickSettingsCounts() {
        val book = told()
        book.notify("a", PullNotify.List)
        val first = sent.last()
        book.notify("a", PullNotify.Muted)
        val second = sent.last()
        book.acked(ok(first))
        assertEquals(setOf("a"), book.saving)
        book.acked(ok(second))
        assertEquals(mapOf("a" to "muted"), book.pulls?.notify)
    }
}
