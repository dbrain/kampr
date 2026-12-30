package dev.kampr.shared

import dev.kampr.shared.push.LiveNotices
import dev.kampr.shared.push.Notice
import dev.kampr.shared.push.NoticeAct
import dev.kampr.shared.push.NoticeAnswer
import dev.kampr.shared.push.NoticeChoice
import dev.kampr.shared.push.NoticePane
import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.Shown
import kotlin.test.Test
import kotlin.test.assertEquals

private class RecordingShade(override val takesWords: Boolean = false) : Shade {
    val log = mutableListOf<String>()
    val shown = mutableMapOf<String, Shown>()
    override val inFront = false
    override val trays = false

    override fun show(slot: String, shown: Shown) {
        log += "${if (shown.sounds) "sound" else "quiet"} ${shown.title}"
        this.shown[slot] = shown
    }

    override fun close(slot: String) {
        log += "close"
        shown -= slot
    }
}

private fun asking(vararg panes: String, alert: Boolean = true, question: String? = null) = Notice(
    title = panes.joinToString("+"),
    count = panes.size,
    pane = panes.singleOrNull(),
    panes = panes.map(::NoticePane),
    alert = alert,
    answer = question?.let { NoticeAnswer(it, listOf(NoticeChoice("1", "Allow"), NoticeChoice("4", "Type", text = true))) },
)

private val nothing = asking(alert = false)

class LiveNoticesTest {
    private val shade = RecordingShade()
    private var watching = emptySet<String>()
    private val pressed = mutableListOf<String>()
    private val live = LiveNotices(shade, { watching }, open = {}, answer = { notice, key, _ -> pressed += "${notice.answer?.id} $key" })

    private fun takes(vararg notices: Notice): List<String> {
        shade.log.clear()
        notices.forEach(live::take)
        return shade.log.toList()
    }

    @Test
    fun whatStoodBeforeTheAppOpenedIsNotNews() {
        assertEquals(emptyList(), takes(asking("a", alert = false)))
        assertEquals(listOf("sound a+b"), takes(asking("a", "b")))
    }

    @Test
    fun whatCameWhileTheSocketWasAwayIsSaidOnceItIsBack() {
        takes(nothing)
        assertEquals(listOf("sound a"), takes(asking("a", alert = false)))
        assertEquals(listOf("quiet a"), takes(asking("a", alert = false)), "the same set again is not news twice")
        assertEquals(listOf("quiet a"), takes(asking("a", alert = false, question = "q1")), "its words arriving late is the same question")
        assertEquals(listOf("sound a"), takes(asking("a", alert = false, question = "q2")))
    }

    @Test
    fun anAnswerElsewhereTakesItDownAndASwipedOneStaysAway() {
        takes(nothing, asking("a"))
        assertEquals(listOf("close"), takes(nothing))
        takes(asking("a", "b"))
        shade.shown.getValue("kampr.blocked").onDismiss()
        assertEquals(emptyList(), takes(asking("b", alert = false)))
    }

    @Test
    fun thePaneInFrontOfSomebodyIsNotToldOf() {
        takes(nothing)
        watching = setOf("a")
        assertEquals(emptyList(), takes(asking("a")))
        assertEquals(listOf("sound a+b"), takes(asking("a", "b")), "the other one still is")
        assertEquals(listOf("close"), takes(asking("a", alert = false)))
    }

    private fun ruled(tag: String, count: Int = 1, alert: Boolean = true, pane: String? = null, act: String? = "W1") = Notice(
        kind = "rule",
        title = tag,
        tag = "kampr.rule.$tag",
        count = count,
        pane = pane,
        panes = listOfNotNull(pane).map(::NoticePane),
        alert = alert,
        act = act?.let { NoticeAct(it, listOf(NoticeChoice("run", "Run"), NoticeChoice("dismiss", "Not now"))) },
    )

    @Test
    fun eachRulesNoticeStandsOnItsOwnAndComesDownAlone() {
        assertEquals(listOf("sound a", "sound b"), takes(ruled("a"), ruled("b")))
        assertEquals(listOf("Run", "Not now"), shade.shown.getValue("kampr.rule.a").choices.map { it.label })
        assertEquals(listOf("close"), takes(ruled("a", count = 0, alert = false)))
        assertEquals(setOf("kampr.rule.b"), shade.shown.keys)
        watching = setOf("p")
        assertEquals(listOf("sound c"), takes(ruled("c", pane = "p")), "it asks something, so seeing the pane is not enough")
        assertEquals(emptyList(), takes(ruled("d", pane = "p", act = null)))
    }

    @Test
    fun aPressAnswersTheQuestionThatWasShownAndWordsAreOfferedOnlyWhereTheyCanBeTyped() {
        takes(nothing, asking("a", question = "q1"))
        val shown = shade.shown.getValue("kampr.blocked")
        takes(asking("a", question = "q2"))
        shown.onChoice("1", null)
        assertEquals(listOf("q1 1"), pressed)
        assertEquals(listOf("1"), shown.choices.map { it.key })
        val typing = RecordingShade(takesWords = true)
        LiveNotices(typing, { emptySet() }, {}, { _, _, _ -> }).take(asking("a", question = "q1"))
        assertEquals(listOf("1", "4"), typing.shown.getValue("kampr.blocked").choices.map { it.key })
    }
}
