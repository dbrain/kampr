package dev.kampr.shared.model

import dev.kampr.shared.wire.ACT_NOTIFY
import dev.kampr.shared.wire.ACT_PROMPT
import dev.kampr.shared.wire.AUTO_START
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoStarter
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.Autos
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

const val PUSHED = "pr.pushed"

// What a rule about more than this one thing compares, and what names this one alone.
private val WIDER = mapOf("pr" to listOf("repo"), "agent" to listOf("cwd"), "machine" to listOf("machine"), "container" to listOf("machine", "container"))
private val ALONE = mapOf("pr" to listOf("url"), "agent" to listOf("pane"))

// The hub does nothing on demand for a rule that only tells somebody.
val AutoRule.acts: Boolean get() = `do`.any { it.act != ACT_NOTIFY }

fun AutoAbout.value(field: String): String? = fields[field]?.text()?.takeIf { it.isNotEmpty() }

private fun JsonElement.text(): String? = when (this) {
    is JsonPrimitive -> contentOrNull
    is JsonArray -> mapNotNull { it.text() }.joinToString(",")
    else -> null
}

private fun AutoAbout.tests(fields: List<String>): List<AutoTest> = fields.mapNotNull { name -> value(name)?.let { AutoTest(name, "is", it) } }

private fun AutoAbout.triggers(autos: Autos): List<String> = autos.triggers.filter { it.source == source }.map { it.name }

fun AutoAbout.widerRule(autos: Autos): AutoRule = AutoRule(on = triggers(autos), `when` = tests(WIDER[source].orEmpty()), start = AUTO_START)

// Null where a rule about this one thing is what `widerRule` already makes.
fun AutoAbout.aloneRule(autos: Autos, key: String): AutoRule? {
    val tests = tests(ALONE[source].orEmpty()).ifEmpty { return null }
    return AutoRule(on = triggers(autos), `when` = tests, start = AUTO_START, once = true, about = key)
}

// The hub's own beginnings for a thing like this one, narrowed as `widerRule` is.
fun AutoAbout.starters(autos: Autos): List<AutoStarter> = autos.starters
    .filter { one -> one.rule.on.isNotEmpty() && one.rule.on.all { autos.trigger(it)?.source == source } }
    .map { one ->
        val tested = one.rule.`when`.map { it.field }
        one.copy(rule = one.rule.copy(`when` = one.rule.`when` + tests(WIDER[source].orEmpty()).filter { it.field !in tested }))
    }

fun AutoAbout.whenPushed(autos: Autos, key: String): AutoRule? {
    if (autos.trigger(PUSHED)?.source != source) return null
    return aloneRule(autos, key)?.copy(on = listOf(PUSHED), `do` = listOf(AutoAct(ACT_PROMPT, text = "{url} has new commits. Review what changed.")))
}

fun AutoAbout.promptNow(autos: Autos, key: String, pane: String, text: String): AutoRule = AutoRule(
    name = "Prompt an agent",
    on = triggers(autos),
    `do` = listOf(AutoAct(ACT_PROMPT, pane = pane, text = text)),
    start = AUTO_START,
    about = key,
)
