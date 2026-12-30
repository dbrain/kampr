package dev.kampr.shared

import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.AutoQueued
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.serialization.json.JsonObject
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

private const val LISTED = """{"t":"managed","op":"auto.list","ok":true,"rid":"r","autos":{"paused":false,
"triggers":[{"name":"pr.asked","source":"pr","label":"You're asked for a review","fields":[{"name":"repo","label":"Repository"},{"name":"url","label":"Address"},{"name":"title","label":"Title"},{"name":"marked","label":"Marked in the list","values":["yes","no"]}]},{"label":"no name"}],
"fills":["url","repo"],"actions":[{"name":"notify","label":"Notify me"},{"name":"run","label":"Run a command"},{"name":"prompt","label":"Prompt an agent"}],
"rules":[{"id":"prs","name":"Pull requests that need you","on":["pr.asked"],"when":[{"field":"marked","is":"is","value":"yes","weight":2}],"do":[{"act":"notify","sound":"bell"}],"enabled":true,"builtin":true,"start":"auto","most":20,"newer":{"a":1}},"nonsense"],
"queue":[{"id":"Q1","rule":"R1","name":"Review it","says":"sam asked","title":"klaxon#230","at":5,"does":"Run it","why":"offline","on":"sand","due":9},{"why":"turn"}],
"starters":[{"label":"Review it","rule":{"name":"R","on":["pr.asked"],"do":[{"act":"run","node":"","args":["x"]}],"start":"tap","wait":600,"at_once":3,"odd":1}},{"rule":{}}],
"waiting":[{"id":"W1","rule":"R1","name":"Review it","title":"klaxon#228","at":1798597119,"does":"Run llm-pr-review","url":"https://x.test/1"}],
"log":[{"at":1798597119,"rule":"R1","name":"Review it","title":"klaxon#228","outcome":"exploded","why":"odd","pane":"n/f:3"}]}}"""

private val NEW = AutoRule(
    name = "Review it",
    on = listOf("pr.asked"),
    `when` = listOf(AutoTest("repo", "like", "megaport/*")),
    `do` = listOf(AutoAct("run", node = "S", args = listOf("llm-pr-review", "{url}"), cwd = "~/src"), AutoAct("prompt", pane = "S/n:4", text = "Look")),
    start = "tap",
    once = true,
    until = 9,
    about = "https://x.test/1",
    wait = 600,
    atOnce = 0,
)

private const val NEW_FRAME =
    """{"name":"Review it","on":["pr.asked"],"when":[{"field":"repo","is":"like","value":"megaport/*"}],"do":[{"act":"run","node":"S","args":["llm-pr-review","{url}"],"cwd":"~/src"},""" +
        """{"act":"prompt","pane":"S/n:4","text":"Look"}],"enabled":true,"start":"tap","once":true,"until":9,"about":"https://x.test/1","wait":600,"at_once":0}"""

class AutosWireTest {
    private fun listed() = assertNotNull((Wire.decode(LISTED) as ServerMsg.Managed).autos)

    @Test
    fun aListIsReadAndWhatCannotBeReadIsLeftOut() {
        val autos = listed()
        assertEquals(listOf("pr.asked"), autos.triggers.map { it.name })
        assertEquals(listOf("url", "repo"), autos.fills)
        assertEquals(listOf("yes", "no"), autos.triggers.single().fields.last().values)
        assertEquals(listOf("prs"), autos.rules.map { it.id })
        assertTrue(autos.rules.single().builtin)
        assertEquals("exploded", autos.log.single().outcome)
        assertEquals("W1", autos.waiting.single().id)
        assertEquals(AutoQueued("Q1", "R1", "Review it", "sam asked", "klaxon#230", 5, "Run it", "offline", due = 9, on = "sand"), autos.queue.single())
        val starter = autos.starters.single()
        assertEquals("Review it" to "", starter.label to starter.rule.`do`.single().node)
        assertEquals(600 to 3, starter.rule.wait to starter.rule.atOnce)
        assertEquals(setOf("odd"), starter.rule.rest.keys, "it is kept whole")
    }

    @Test
    fun aRuleGoesBackWithWhatThisAppCannotRead() {
        val rule = listed().rules.single()
        val sent = Wire.json.parseToJsonElement(Wire.encode(ClientMsg.Manage(AutoOp.SetRule("H", rule.copy(enabled = false)), "r"))) as JsonObject
        val raw = ((Wire.json.parseToJsonElement(LISTED) as JsonObject)["autos"] as JsonObject)["rules"].toString().substringAfter('[').substringBeforeLast(",\"nonsense\"")
        assertEquals(Wire.json.parseToJsonElement(raw.replace("\"enabled\":true", "\"enabled\":false")), sent["rule"])
    }

    @Test
    fun eachOpIsTheFrameTheHubReads() {
        val frames = listOf(
            AutoOp.ListAll("H") to """"op":"auto.list","node":"H"""",
            AutoOp.SetRule("H", NEW) to """"op":"auto.set","node":"H","rule":$NEW_FRAME""",
            AutoOp.Drop("H", "R") to """"op":"auto.drop","node":"H","id":"R"""",
            AutoOp.Pause("H", true) to """"op":"auto.pause","node":"H","mode":"on"""",
            AutoOp.Pause("H", false) to """"op":"auto.pause","node":"H","mode":"off"""",
            AutoOp.About("H", "k") to """"op":"auto.about","node":"H","key":"k"""",
            AutoOp.Try("H", NEW) to """"op":"auto.try","node":"H","rule":$NEW_FRAME""",
            AutoOp.Now("H", NEW, "k") to """"op":"auto.now","node":"H","rule":$NEW_FRAME,"key":"k"""",
            AutoOp.Now("H", NEW.copy(id = "R"), "k") to """"op":"auto.now","node":"H","id":"R","key":"k"""",
            AutoOp.Run("H", "W") to """"op":"auto.run","node":"H","id":"W"""",
            AutoOp.Dismiss("H", "W") to """"op":"auto.dismiss","node":"H","id":"W"""",
        )
        for ((op, fields) in frames) assertEquals("""{"t":"manage",$fields,"rid":"r1"}""", Wire.encode(ClientMsg.Manage(op, "r1")))
    }

    @Test
    fun theOtherAnswersAreRead() {
        val about = (Wire.decode("""{"t":"managed","op":"auto.about","ok":true,"about":{"source":"pr","title":"t","fields":{"repo":"a/b","tags":["x"]},"rules":["prs"]}}""") as ServerMsg.Managed).about
        assertEquals(listOf("prs"), about?.rules)
        val tried = Wire.decode("""{"t":"managed","op":"auto.try","ok":true,"would":[{"title":"t","at":5,"does":"d"},7]}""") as ServerMsg.Managed
        assertEquals(listOf("d"), tried.would?.map { it.does })
        assertEquals("S/n:9", (Wire.decode("""{"t":"managed","op":"auto.now","ok":true,"pane":"S/n:9"}""") as ServerMsg.Managed).pane)
        assertEquals("turn", (Wire.decode("""{"t":"managed","op":"auto.run","ok":true,"queued":"turn"}""") as ServerMsg.Managed).queued)
        for ((caps, offered) in listOf("""{"manage":true,"autos":true}""" to true, """{"manage":true}""" to false)) {
            val hello = Wire.decode("""{"t":"hello","protocol":1,"node_id":"H","caps":$caps}""") as ServerMsg.Hello
            assertEquals(offered, hello.caps.autos)
        }
        assertFalse(listed().paused)
    }
}
