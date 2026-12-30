package dev.kampr.shared

import dev.kampr.shared.model.Together
import dev.kampr.shared.model.aloneRule
import dev.kampr.shared.model.draftOf
import dev.kampr.shared.model.newDraft
import dev.kampr.shared.model.starters
import dev.kampr.shared.model.whenPushed
import dev.kampr.shared.model.widerRule
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class RuleDraftTest {
    @Test
    fun aRuleOpenedAndSavedIsTheSameRule() {
        for (rule in AUTOS.rules) assertEquals(rule, draftOf(rule).rule(AUTOS))
    }

    @Test
    fun aTypedCommandIsSentAsItsWordsAndNeverAsALine() {
        val draft = draftOf(REVIEW)
        val typed = draft.type(draft.acts.single().row, "sh -c \"echo hi && rm x\" {url} ")
        assertEquals(listOf("sh", "-c", "echo hi && rm x", "{url}"), typed.rule(AUTOS).`do`.single().args)
        assertEquals("sh -c \"echo hi && rm x\" {url} ", typed.acts.single().typed)
    }

    @Test
    fun whatIsMissingIsSaidUntilNothingIs() {
        var draft = newDraft()
        fun says(what: String?) = assertEquals(what, draft.missing().firstOrNull())
        says("Choose when it starts.")
        draft = draft.pick("pr.asked")
        says("Choose what it does.")
        draft = draft.addTest(AutoTest("repo"))
        says("A condition has nothing to compare with.")
        draft = draft.dropTest(draft.tests.single().row).addAct(AutoAct("run"))
        says("Choose the machine to run on.")
        val row = draft.acts.single().row
        draft = draft.act(row, AutoAct("run", node = "S"))
        says("Type the command to run.")
        draft = draft.type(row, "make").addAct(AutoAct("prompt"))
        says("Choose the session to prompt.")
        val prompt = draft.acts.last().row
        draft = draft.act(prompt, AutoAct("prompt", pane = "S/n:4"))
        says("Type what to say to it.")
        draft = draft.act(prompt, AutoAct("prompt", pane = "S/n:4", text = "go"))
        says(null)
        for ((most, ok) in listOf("0" to false, "x" to false, "7" to true, "" to true)) assertEquals(ok, draft.copy(most = most).missing().isEmpty(), most)
        assertEquals("You're asked for a review", draft.rule(AUTOS).name)
        assertNull(draft.rule(AUTOS).most)
    }

    @Test
    fun everythingAStarterLeavesOpenIsSaidAtOnce() {
        val draft = draftOf(AUTO_STARTERS.first().rule)
        assertEquals(listOf("Choose the machine to run on."), draft.missing())
        val both = draft.addAct(AutoAct("prompt", pane = ""))
        assertEquals(listOf("Choose the machine to run on.", "Choose the session to prompt.", "Type what to say to it."), both.missing())
    }

    @Test
    fun whenAndHowManyGoBackAsTheyWereChosen() {
        for (rule in listOf(REVIEW.copy(wait = 90, atOnce = 0), REVIEW.copy(atOnce = 3), REVIEW)) assertEquals(rule, draftOf(rule).rule(AUTOS))
        assertEquals(REVIEW, draftOf(REVIEW.copy(wait = 0, atOnce = 1)).rule(AUTOS), "what is so anyway is left out")
        val several = draftOf(REVIEW).copy(together = Together.Several)
        for ((typed, ok) in listOf("2" to true, "50" to true, "51" to false, "1" to false, "x" to false, "" to false)) assertEquals(ok, several.copy(several = typed).missing().isEmpty(), typed)
    }

    @Test
    fun aNotificationOfWhatIsSoNowDoesNotWait() {
        val told = AutoRule(id = "R", name = "Told", on = listOf("agent.done"), `do` = listOf(AutoAct("notify")))
        val cases = listOf(
            told to false,
            told.copy(on = listOf("agent.done", "pr.asked")) to true,
            told.copy(on = listOf("pr.asked")) to true,
            told.copy(once = true) to true,
            told.copy(start = "tap") to true,
            told.copy(`do` = REVIEW.`do`) to true,
        )
        for ((rule, waits) in cases) {
            val draft = draftOf(rule).copy(wait = 60)
            assertEquals(waits, draft.waits, rule.toString())
            assertEquals(60.takeIf { waits }, draft.rule(AUTOS).wait)
        }
    }

    @Test
    fun aStarterIsOfferedForAThingOfItsKindAndNarrowedToIt() {
        val pr = AutoAbout("pr", "klaxon#228", mapOf("repo" to JsonPrimitive("megaport/klaxon")))
        val autos = AUTOS.copy(starters = AUTO_STARTERS)
        assertEquals(listOf(listOf(AutoTest("marked", "is", "yes"), AutoTest("repo", "is", "megaport/klaxon")), listOf(AutoTest("repo", "is", "megaport/klaxon"))), pr.starters(autos).map { it.rule.`when` })
        val narrowed = AUTO_STARTERS.take(1).map { it.copy(rule = it.rule.copy(`when` = listOf(AutoTest("repo", "like", "a/*")))) }
        assertEquals(listOf(AutoTest("repo", "like", "a/*")), pr.starters(autos.copy(starters = narrowed)).single().rule.`when`, "its own word on it stands")
        assertEquals(emptyList(), AutoAbout("machine", "sand").starters(autos))
    }

    @Test
    fun aRuleAboutAThingStartsFromItsOwnFields() {
        val pr = AutoAbout("pr", "klaxon#228", mapOf("repo" to JsonPrimitive("megaport/klaxon"), "url" to JsonPrimitive(KLAXON)))
        val prs = listOf("pr.asked", "pr.replied", "pr.pushed")
        val wider = pr.widerRule(AUTOS)
        assertEquals(prs to listOf(AutoTest("repo", "is", "megaport/klaxon")), wider.on to wider.`when`)
        assertEquals(false to null, wider.once to wider.about)
        val alone = pr.aloneRule(AUTOS, KLAXON)!!
        assertEquals(prs to listOf(AutoTest("url", "is", KLAXON)), alone.on to alone.`when`)
        assertEquals(true to KLAXON, alone.once to alone.about)
        val pushed = pr.whenPushed(AUTOS, KLAXON)!!
        assertEquals(listOf("pr.pushed") to "prompt", pushed.on to pushed.`do`.single().act)
        assertNull(pr.whenPushed(AUTOS.copy(triggers = AUTOS.triggers.take(2)), KLAXON), "a hub that does not announce it")
        val machine = AutoAbout("machine", "sand", mapOf("machine" to JsonPrimitive("sand")))
        assertEquals(listOf(AutoTest("machine", "is", "sand")), machine.widerRule(AUTOS).`when`)
        assertNull(machine.aloneRule(AUTOS, "S"))
        assertEquals(emptyList(), AutoAbout("tide", "t").widerRule(AUTOS).`when`)
    }
}
