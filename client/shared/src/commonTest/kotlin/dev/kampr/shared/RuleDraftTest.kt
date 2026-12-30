package dev.kampr.shared

import dev.kampr.shared.model.aloneRule
import dev.kampr.shared.model.draftOf
import dev.kampr.shared.model.newDraft
import dev.kampr.shared.model.whenPushed
import dev.kampr.shared.model.widerRule
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoAct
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
        fun says(what: String?) = assertEquals(what, draft.missing())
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
        for ((most, ok) in listOf("0" to false, "x" to false, "7" to true, "" to true)) assertEquals(ok, draft.copy(most = most).missing() == null, most)
        assertEquals("You're asked for a review", draft.rule(AUTOS).name)
        assertNull(draft.rule(AUTOS).most)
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
