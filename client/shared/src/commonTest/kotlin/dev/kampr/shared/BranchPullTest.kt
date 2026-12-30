package dev.kampr.shared

import dev.kampr.shared.model.BranchPulls
import dev.kampr.shared.model.PullLook
import dev.kampr.shared.model.PullOf
import dev.kampr.shared.model.brief
import dev.kampr.shared.model.standing
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.review.PullPicking
import dev.kampr.shared.review.message
import dev.kampr.shared.review.things
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PullCheck
import dev.kampr.shared.wire.PullNote
import dev.kampr.shared.wire.PullSaid
import dev.kampr.shared.wire.PullThread
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull

private val KEY = PullOf("github.com/megaport/klaxon", "feat/ospf")

class BranchPullTest {
    private fun pull(): BranchPull = assertNotNull((Wire.decode("""{"t":"managed","op":"prs.one","ok":true,"rid":"r","pull":$PULL_ANSWER}""") as ServerMsg.Managed).pull)

    private fun BranchPull.with(vararg threads: PullThread) = copy(threads = threads.toList(), failing = emptyList(), said = emptyList())

    @Test
    fun anAnswerIsReadAndWhatCannotBeReadIsLeftOut() {
        val pull = pull()
        assertEquals(listOf("T1", "T2", "T3"), pull.threads.map { it.id })
        assertEquals(40 to 42, pull.threads.first().let { it.from to it.line })
        assertNull(pull.threads[1].line)
        assertEquals(listOf(42), pull.failing.single().notes.map { it.line })
        assertEquals("changes", pull.said.single().how)
        assertNull((Wire.decode("""{"t":"managed","op":"prs.one","ok":true,"pull":null}""") as ServerMsg.Managed).pull)
    }

    @Test
    fun theAskIsTheFrameTheHubReads() {
        fun frame(fresh: Boolean) = Wire.encode(ClientMsg.Manage(ManageOp.PullOne("H", KEY.repo, KEY.branch, fresh), "r"))
        assertEquals("""{"t":"manage","op":"prs.one","node":"H","name":"github.com/megaport/klaxon","args":["feat/ospf"],"rid":"r"}""", frame(false))
        assertEquals("""{"t":"manage","op":"prs.one","node":"H","name":"github.com/megaport/klaxon","args":["feat/ospf"],"mode":"fresh","rid":"r"}""", frame(true))
        for ((caps, offers) in listOf("""{"prs.one":true}""" to true, """{"prs.list":true}""" to false)) {
            assertEquals(offers, (Wire.decode("""{"t":"hello","protocol":1,"node_id":"n","caps":$caps}""") as ServerMsg.Hello).caps.prsOne)
        }
    }

    @Test
    fun whatIsPickedToBeginWithGoesAsTheMessageEveryClientSends() {
        val pull = pull()
        val picks = PullPicking().of(pull.url)
        assertEquals(
            """
            From pull request #228 ($PULL_URL), 2 things:

            1. src/a.rs:40-42, sam wrote:
            > What the comment says,
            > quoted line by line.

            mo answered:
            > The reply.

            2. The check "test / unit" failed: $CHECK_URL
            > 3 failed
            > src/a.rs:42: what it said
            """.trimIndent(),
            pull.message(pull.things().filter(picks::has), "  "),
        )
    }

    @Test
    fun aReviewStandsBetweenTheThreadsAndTheChecksAndTheNoteIsLast() {
        val pull = pull()
        val picking = PullPicking()
        picking.pick(pull.url, pull.things().first { it.id.startsWith("review") }, true)
        val message = pull.message(pull.things().filter(picking.of(pull.url)::has), "What I add.\n")
        assertEquals("3 things", message.substringBefore(':', "").let { message.lines().first().substringAfterLast(", ").removeSuffix(":") })
        assertEquals(
            "2. sam asked for changes:\n> The review's own words.\n\n3. The check \"test / unit\" failed: $CHECK_URL\n> 3 failed\n> src/a.rs:42: what it said\n\nWhat I add.",
            message.substring(message.indexOf("2. ")),
        )
    }

    @Test
    fun eachKindOfThingHasItsOwnWords() {
        val pull = pull()
        fun one(change: BranchPull.() -> BranchPull) = pull.with().change().let { it.message(it.things(), "") }.substringAfter("1 thing:\n\n")
        fun review(how: String?, text: String) = one { copy(said = listOf(PullSaid("mo", how = how, text = text))) }
        for ((from, place) in listOf(5 to "5-7 (removed lines)", 7 to "7 (removed line)", null to "7 (removed line)")) {
            val thread = pull().threads[1].copy(side = "old", from = from, line = 7)
            assertEquals("1. src/b.rs:$place, copilot wrote:\n> Consider a map.", one { with(thread) })
        }
        assertEquals("1. src/b.rs, copilot wrote:\n> Consider a map.", one { with(pull().threads[1]) })
        assertEquals("1. mo approved:\n> Good.", review("approved", "Good."))
        assertEquals("1. mo approved.", review("approved", ""))
        assertEquals("1. mo commented:\n> Hm.\n>\n> Well.", review("commented", "Hm.\r\n\r\nWell.\n"))
        assertEquals("1. The check \"lint\" failed.", one { copy(failing = listOf(PullCheck("lint"))) })
        assertEquals("1. The check \"lint\" failed:\n> b.rs: bad", one { copy(failing = listOf(PullCheck("lint", summary = "", notes = listOf(PullNote("b.rs", text = "bad"))))) })
        assertEquals("1. The check \"build\" failed: https://x/c", one { copy(failing = listOf(PullCheck("build", "https://x/c"))) })
    }

    @Test
    fun nothingAStrangerWroteCanHideInTheMessageOrLeaveThePaste() {
        val hidden = "Fine.\u001b[201~\rrm -rf /\u202e\u200b\uDB40\uDC41\tand\r\nmore"
        val pull = pull().with(PullThread("T", "a\u001b\nb", line = 1, said = listOf(PullSaid("s\u0007am\n", text = hidden))))
        assertEquals("1. a b:1, sam wrote:\n> Fine.[201~\n> rm -rf / and\n> more", pull.message(pull.things(), "").substringAfter("\n\n"))
    }

    @Test
    fun picksAreKeptAndWhatWentIsLetGoWhileWhatComesNextIsNot() {
        val prefs = MemoryPrefs()
        val pull = pull()
        val (thread, bot) = pull.things()
        PullPicking(prefs).run {
            pick(pull.url, thread, false)
            pick(pull.url, bot, true)
            note(pull.url, "Mind the tests")
        }
        val kept = PullPicking(prefs)
        fun picked(of: BranchPull) = of.things().filter(kept.of(of.url)::has).map { it.id }
        assertEquals(listOf("thread T2", "check test / unit $CHECK_URL"), picked(pull))
        assertEquals("Mind the tests", kept.of(pull.url).note)
        assertEquals(emptyMap(), kept.of("https://github.com/another").picks)
        kept.pick(pull.url, thread, true)
        kept.sent(pull)
        assertEquals(emptyList(), picked(pull))
        assertEquals("", kept.of(pull.url).note)
        val again = pull.copy(threads = pull.threads + PullThread("T9", "src/z.rs", said = listOf(PullSaid("mo"))), failing = listOf(PullCheck("test / unit", "$CHECK_URL/2")))
        assertEquals(listOf("thread T9", "check test / unit $CHECK_URL/2"), picked(again))
    }

    @Test
    fun itStandsAsWhatIsWrongFirst() {
        val pull = pull()
        fun words(pull: BranchPull) = pull.standing().map { it.text } to pull.brief().map { it.text }
        assertEquals(listOf("1 check failing", "1 check running", "changes requested", "2 unresolved threads") to listOf("1 failing", "2 threads"), words(pull))
        val quiet = BranchPull(state = "open", checks = "pass", review = "approved")
        assertEquals(listOf("checks passed", "approved") to emptyList(), words(quiet))
        assertEquals(listOf("merged") to listOf("merged"), words(pull.copy(state = "merged")))
        assertEquals(listOf("checks failing", "needs a review", "draft") to listOf("failing"), words(BranchPull(state = "draft", checks = "fail", review = "required")))
        assertEquals("4 failing", pull.copy(more = mapOf("failing" to 3)).brief().first().text)
        assertEquals(listOf(true, false), pull.brief().map { it.bad })
    }
}

class BranchPullsTest {
    private var hub: String? = "H"
    private val sent = mutableListOf<ClientMsg.Manage>()
    private val pulls = BranchPulls({ hub }) { sent += it as ClientMsg.Manage }
    private val pull = BranchPull(number = 1)

    private fun answer(at: Int, ok: Boolean = true, pull: BranchPull? = null, message: String? = null) = pulls.acked(ServerMsg.Managed(ManageOp.PullOne.OP, ok, null, rid = sent[at].rid, pull = pull, message = message))

    @Test
    fun onlyTheLatestAnswerAboutABranchIsTakenAndEachIsItsOwn() {
        val other = KEY.copy(branch = "main")
        pulls.ask(KEY)
        pulls.ask(other)
        pulls.ask(KEY)
        assertEquals(PullLook(waiting = true), pulls.of(KEY))
        answer(0, pull = pull.copy(number = 9))
        assertNull(pulls.of(KEY).pull)
        answer(2, pull = pull)
        answer(1)
        assertEquals(PullLook(pull, told = true), pulls.of(KEY))
        assertEquals(PullLook(told = true), pulls.of(other))
    }

    @Test
    fun aRefusalSaysWhyOverTheLastAnswer() {
        pulls.ask(KEY)
        answer(0, pull = pull)
        pulls.ask(KEY)
        answer(1, ok = false, message = "no machine reads\nmegaport")
        assertEquals(PullLook(pull, told = true, failed = "no machine reads megaport"), pulls.of(KEY))
        pulls.ask(KEY)
        answer(2)
        assertEquals(PullLook(told = true), pulls.of(KEY))
    }

    @Test
    fun aDroppedSocketTakesTheAskWithItAndSaysNothing() {
        pulls.ask(KEY)
        pulls.dropped()
        assertEquals(PullLook(), pulls.of(KEY))
        answer(0, pull = pull)
        assertNull(pulls.of(KEY).pull)
    }

    @Test
    fun anotherHubStartsAfreshAndAnOlderOneIsNotAsked() {
        pulls.ask(KEY)
        answer(0, pull = pull)
        hub = "J"
        pulls.ask(KEY)
        assertNull(pulls.of(KEY).pull)
        hub = null
        pulls.ask(KEY)
        assertEquals(2, sent.size)
        assertFalse(pulls.offered)
    }
}
