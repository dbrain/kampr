package dev.kampr.shared

import dev.kampr.shared.model.fills
import dev.kampr.shared.model.summary
import dev.kampr.shared.model.unfilled
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoTest
import kotlin.test.Test
import kotlin.test.assertEquals

class AutoWordsTest {
    @Test
    fun aRuleIsSaidInWords() {
        val table = AUTOS.rules.associateBy { it.id }
        val wanted = listOf(
            table["R1"] to "When you're asked for a review, if repository is megaport/*, run llm-pr-review {url} on claude-sandbox",
            table["blocked"] to "When an agent needs you, notify me",
            table["prs"] to "When you're asked for a review or someone answered yours, if marked in the list is yes, notify me",
            table["R2"] to "When new commits on one you reviewed, if address is $KLAXON, ask me first, then prompt claude · klaxon: {url} has new commits.",
            table["R3"] to "When moon.rose, if phase near full, turn the lights on",
            REVIEW.copy(
                `when` = listOf(AutoTest("repo", "not", "a/b, c/d"), AutoTest("author", "has", "bot")),
                `do` = listOf(AutoAct("notify"), AutoAct("run", node = "S", args = listOf("echo", "two words"), cwd = "~/src")),
            ) to "When you're asked for a review, if repository is not a/b or c/d and author contains bot, notify me, then run echo 'two words' on claude-sandbox in ~/src",
        )
        for ((rule, words) in wanted) assertEquals(words, rule!!.summary(AUTOS, NAMES))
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
