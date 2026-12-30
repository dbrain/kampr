package dev.kampr.shared

import dev.kampr.shared.model.fills
import dev.kampr.shared.model.sourceWord
import dev.kampr.shared.model.spanWord
import dev.kampr.shared.model.summary
import dev.kampr.shared.model.thingWord
import dev.kampr.shared.model.togetherWord
import dev.kampr.shared.model.unfilled
import dev.kampr.shared.model.whyWord
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoField
import dev.kampr.shared.wire.AutoQueued
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.AutoTrigger
import kotlin.test.Test
import kotlin.test.assertEquals

class AutoWordsTest {
    @Test
    fun aRuleIsSaidInWords() {
        val table = AUTOS.rules.associateBy { it.id }
        val wanted = listOf(
            table["R1"] to "When you're asked for a review, if repository is megaport/*, run llm-pr-review {url} on claude-sandbox",
            table["blocked"] to "When an agent needs you, notify me",
            table["prs"] to "When you're asked for a review or someone answered yours, if marked in the list, notify me",
            table["R2"] to "When someone pushes to one you reviewed, if address is $KLAXON, ask me first, then prompt claude · klaxon: {url} has new commits.",
            table["R3"] to "When moon.rose, if phase near full, turn the lights on",
            REVIEW.copy(
                `when` = listOf(AutoTest("repo", "not", "a/b, c/d"), AutoTest("author", "has", "bot")),
                `do` = listOf(AutoAct("notify"), AutoAct("run", node = "S", args = listOf("echo", "two words"), cwd = "~/src")),
            ) to "When you're asked for a review, if repository is not a/b or c/d and author contains bot, notify me, then run echo 'two words' on claude-sandbox in ~/src",
            REVIEW.copy(on = listOf("run.finished"), `when` = listOf(AutoTest("ok", "is", "no"))) to "When a command ends, if it failed, run llm-pr-review {url} on claude-sandbox",
            REVIEW.copy(`when` = listOf(AutoTest("marked", "not", "yes,no"), AutoTest("marked", "not", "no"))) to "When you're asked for a review, if marked in the list is not yes or no and marked in the list, run llm-pr-review {url} on claude-sandbox",
            REVIEW.copy(wait = 300) to "When you're asked for a review, if repository is megaport/*, once nothing has changed for 5 minutes, run llm-pr-review {url} on claude-sandbox",
            AUTO_STARTERS[0].rule to "When you're asked for a review, if marked in the list, ask me first, then run claude 'Review {url}. Post nothing to GitHub.' on a machine you choose",
            AUTO_STARTERS[1].rule to "When someone pushes to one you reviewed, once nothing has changed for 10 minutes, ask me first, then prompt a session you choose: Look at {url}.",
        )
        for ((rule, words) in wanted) assertEquals(words, rule!!.summary(AUTOS, NAMES))
    }

    @Test
    fun whyEachWaitsAndHowMany() {
        val now = AUTO_NOW * 1000.0
        fun word(why: String, due: Long? = null, on: String? = null, next: Boolean = true) = AutoQueued("Q", why = why, due = due, on = on).whyWord(next, now)
        assertEquals("waiting for claude-sandbox to come back", word("offline", on = "claude-sandbox"))
        assertEquals("waiting for its machine to come back", word("offline"))
        assertEquals(listOf("next in turn", "waiting its turn"), listOf(word("turn"), word("turn", next = false)))
        val left = listOf(-5L to "any moment now", 1L to "in 1 min", 240L to "in 4 min", 241L to "in 5 min", 3_600L to "in 1 h", 5_400L to "in 1 h 30 min")
        for ((seconds, said) in left) assertEquals(said, word("wait", due = AUTO_NOW + seconds))
        assertEquals("waiting until automations are on again", word("paused"))
        assertEquals("tides", word("tides"))
        assertEquals(listOf(null, null, "All at once", "Up to 3 at once"), listOf(null, 1, 0, 3).map { REVIEW.copy(atOnce = it).togetherWord() })
        assertEquals(listOf("1 minute", "90 seconds", "2 hours", "1 day"), listOf(60, 90, 7_200, 86_400).map(::spanWord))
    }

    @Test
    fun aSessionThatOpensOrClosesReadsAsASentence() {
        val fields = listOf(AutoField("kind", "Kind", listOf("terminal", "command")), AutoField("command", "Command"), AutoField("started_by", "Started by the agent"))
        val autos = AUTOS.copy(triggers = AUTOS.triggers + AutoTrigger("session.opened", "session", "A session opens", fields) + AutoTrigger("session.closed", "session", "A session closes", fields))
        val rule = AutoRule(on = listOf("session.opened", "session.closed"), `when` = listOf(AutoTest("kind", "is", "command")), `do` = listOf(AutoAct("notify")))
        assertEquals("When a session opens or a session closes, if kind is command, notify me", rule.summary(autos, NAMES))
        assertEquals("Sessions" to "session", sourceWord("session") to thingWord("session"))
    }

    @Test
    fun onlyFieldsEveryTriggerCarriesAndNoProseCanBeFilledIn() {
        assertEquals(listOf("machine", "repo", "url", "author"), AUTOS.fills(listOf("pr.asked", "pr.replied")))
        assertEquals(listOf("machine"), AUTOS.fills(listOf("pr.asked", "agent.done")))
        assertEquals(emptyList(), AUTOS.fills(listOf("tide.turned")))
        assertEquals(emptyList(), AUTOS.copy(fills = emptyList()).fills(listOf("pr.asked")), "only what the hub says may be")
        assertEquals(listOf("{title}", "{cwd}"), AUTOS.unfilled("say {title} about {url} in {cwd}, {NOT} {env}", listOf("pr.asked")), "braces round anything else are the text's own")
    }
}
