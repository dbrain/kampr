package dev.kampr.shared

import dev.kampr.shared.model.PullFact
import dev.kampr.shared.model.PullRule
import dev.kampr.shared.model.accountLines
import dev.kampr.shared.model.botLine
import dev.kampr.shared.model.facts
import dev.kampr.shared.model.muted
import dev.kampr.shared.model.name
import dev.kampr.shared.model.reason
import dev.kampr.shared.model.ruleFor
import dev.kampr.shared.model.sections
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.PullAccount
import dev.kampr.shared.wire.PullBot
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val NOW = 1_798_597_119_000.0
private const val DEC_22 = 1_797_940_800L

private fun pull(group: String = "needs", why: String = "", who: String? = null, others: Int = 0, at: Long = 0) = PullRequest("https://github.com/a/b/pull/1", repo = "a/b", number = 1, group = group, why = why, who = who, others = others, `when` = at)

class PullWordsTest {
    @Test
    fun aRowSaysWhyItIsThere() {
        val cases = listOf(
            pull(why = "dismissed", who = "SKK", at = DEC_22, others = 6) to "your review was dismissed · 22 Dec",
            pull(why = "asked", who = "SKK", others = 6) to "SKK asked you and 6 others",
            pull(why = "asked", who = "SKK", others = 1) to "SKK asked you and 1 other",
            pull(why = "asked", who = "SKK") to "SKK asked you",
            pull(why = "asked", others = 6) to "you and 6 others were asked",
            pull(why = "asked") to "you were asked",
            pull(why = "team", who = "SKK") to "SKK asked a team of yours",
            pull(why = "team") to "a team of yours was asked",
            pull(why = "approved", who = "CpuID") to "approved by CpuID",
            pull(why = "approved") to "approved",
            pull(why = "changes", who = "CpuID") to "CpuID asked for changes",
            pull(why = "replied", who = "CpuID") to "CpuID commented after you",
            pull(why = "replied") to "somebody commented after you",
            pull(why = "pushed", who = "CpuID") to "CpuID pushed after you",
            pull(why = "merged", who = "CpuID") to "merged by CpuID",
            pull(why = "closed", who = "CpuID") to "closed by CpuID",
            pull(why = "waiting") to "waiting for a review",
            pull(why = "enqueued", who = "CpuID", at = DEC_22) to "enqueued · CpuID · 22 Dec",
            pull() to "",
        )
        for ((row, said) in cases) assertEquals(said, row.reason(NOW) { 0.0 }, row.toString())
    }

    @Test
    fun whatElseARowCarries() {
        val own = pull("mine", why = "replied")
        val cases = listOf(
            own.copy(checks = "pass") to emptyList(),
            own.copy(checks = "fail", review = "approved") to listOf(PullFact("checks failing", bad = true), PullFact("approved")),
            own.copy(checks = "pending", state = "draft") to listOf(PullFact("checks running"), PullFact("draft")),
            own.copy(review = "required") to listOf(PullFact("needs a review")),
            own.copy(why = "waiting", review = "required") to emptyList(),
            own.copy(why = "changes", review = "changes") to emptyList(),
            pull(why = "asked").copy(review = "required", checks = "odd") to emptyList(),
            pull("changed", why = "merged").copy(state = "merged") to emptyList(),
            pull("changed", why = "replied").copy(state = "merged") to listOf(PullFact("merged")),
        )
        for ((row, facts) in cases) assertEquals(facts, row.facts(), row.toString())
        assertEquals("bot · copilot · 22 Dec", own.copy(bot = PullBot("copilot", DEC_22)).botLine(NOW) { 0.0 })
        assertNull(own.botLine(NOW) { 0.0 })
    }

    @Test
    fun sectionsStandInOneOrderAndAnUnknownGroupKeepsItsRows() {
        val pulls = Pulls(
            prs = listOf("old", "queue", "bots", "changed", "mine", "needs", "needs").mapIndexed { at, group -> pull(group).copy(number = at.toLong()) },
            more = mapOf("team" to 119, "needs" to 2, "mine" to 0),
        )
        assertEquals(
            listOf("Needs you 4", "Yours 1", "Changed since you looked 1", "Queue 1", "Your teams 119 folded", "Bots 1 folded", "Older than 30 days 1 folded"),
            pulls.sections().map { "${it.title} ${it.count}${if (it.folded) " folded" else ""}" },
        )
        assertEquals(listOf(5L, 6L), pulls.sections().first().rows.map { it.number })
        assertEquals(emptyList(), Pulls().sections())
    }

    @Test
    fun aRepositorysOwnSettingWinsOverItsOrganisations() {
        val pulls = Pulls(notify = mapOf("megaport" to "muted", "megaport/klaxon" to "list", "acme/a" to "muted"))
        assertEquals(PullRule("list", "megaport/klaxon"), pulls.ruleFor("megaport/klaxon"))
        assertEquals(PullRule("muted", "megaport"), pulls.ruleFor("megaport/other"))
        assertEquals(PullRule("named", null), pulls.ruleFor("iflix/app"))
        assertEquals(listOf("acme/a", "megaport"), pulls.muted)
    }

    @Test
    fun whatAnAccountCannotReadIsALineEach() {
        val accounts = listOf(
            PullAccount("github.com", "dbrain", "A", blocked = listOf("megaport", "acme")),
            PullAccount("github.com", "dbrain", "B", blocked = listOf("megaport"), trouble = "token expired"),
            PullAccount("ghe.example", "db", "C", trouble = "no route"),
        )
        assertEquals(
            listOf(
                "megaport needs SSO on every machine logged in as dbrain",
                "acme needs SSO on every machine logged in as dbrain",
                "dbrain on threnody · token expired",
                "db at ghe.example on C · no route",
            ),
            accountLines(accounts, mapOf("B" to "threnody")),
        )
    }

    @Test
    fun strangersWordsCannotMoveWhatIsAroundThem() {
        val cases = listOf("a\nb\t c" to "a b c", "x\u202Egpj\u200B.exe" to "xgpj.exe", "\u001B[31mred" to "[31mred", " é ✅ 日本 " to "é ✅ 日本", "🚀 up" to "🚀 up")
        for ((raw, plain) in cases) assertEquals(plain, plainText(raw))
        assertEquals("evil asked you", pull(why = "asked", who = "ev\u202Eil").reason(NOW) { 0.0 })
        assertEquals("a/b#1", pull().copy(repo = "a/\u200Bb").name())
    }

    @Test
    fun onlyAnHttpsPageIsOpened() {
        for (bad in listOf("", "http://github.com/a", "javascript:alert(1)", "https:github.com", "file:///etc/passwd", "https://a b", "intent://x")) assertNull(httpsUrl(bad), bad)
        assertEquals("https://github.com/a", httpsUrl(" https://github.com/a "))
    }

    @Test
    fun anAnswerFromANewerHubLosesNothingItCanRead() {
        val ack = Wire.decode(
            """{"t":"managed","op":"prs.list","ok":true,"rid":"r","pulls":{"at":5,"later":1,"prs":[
                {"url":"https://github.com/a/b/pull/1","number":1,"group":"queue","why":"enqueued","who":null,"new":{}},
                {"number":2},
                {"url":"https://github.com/a/b/pull/3","group":"mine","loud":true,"bot":{"who":"copilot","when":7}}],
               "more":{"team":119},"accounts":[{"login":"dbrain","blocked":["megaport"]},7],"notify":{"megaport":"named"}}}""",
        ) as ServerMsg.Managed
        val pulls = requireNotNull(ack.pulls)
        assertEquals(listOf("queue", "mine"), pulls.prs.map { it.group })
        assertEquals(PullBot("copilot", 7), pulls.prs[1].bot)
        assertEquals(listOf("dbrain"), pulls.accounts.map { it.login })
        assertEquals(mapOf("team" to 119), pulls.more)
    }

    @Test
    fun aNodeSaysInItsGreetingThatItListsPullRequests() {
        for ((caps, lists) in listOf("""{"prs.list":true}""" to true, """{"manage":true}""" to false)) {
            val hello = Wire.decode("""{"t":"hello","protocol":1,"node_id":"n","caps":$caps}""") as ServerMsg.Hello
            assertEquals(lists, hello.caps.prsList)
        }
    }
}
