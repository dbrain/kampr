package dev.kampr.shared.model

import dev.kampr.shared.util.displayArgv
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.ACT_NOTIFY
import dev.kampr.shared.wire.ACT_PROMPT
import dev.kampr.shared.wire.ACT_RUN
import dev.kampr.shared.wire.AUTO_TAP
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoField
import dev.kampr.shared.wire.AutoQueued
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.AutoTrigger
import dev.kampr.shared.wire.Autos

// What this device calls the machines and sessions a rule names by id.
class AutoNames(val machine: (String) -> String, val pane: (String) -> String)

fun Herd.autoNames(): AutoNames = AutoNames(
    { id -> nodes.firstOrNull { it.id == id }?.name ?: id },
    { id -> panes.firstOrNull { it.id == id }?.let(::paneTitle) ?: "a session that has ended" },
)

fun Autos.trigger(name: String): AutoTrigger? = triggers.firstOrNull { it.name == name }

fun Autos.triggerWord(name: String): String = plainText(trigger(name)?.label.orEmpty()).ifEmpty { plainText(name) }

// Every field any of these triggers carries, in the order the hub gives them.
fun Autos.fieldsOf(triggers: List<String>): List<AutoField> = triggers.mapNotNull(::trigger).flatMap { it.fields }.distinctBy { it.name }

fun List<AutoField>.word(name: String): String = plainText(firstOrNull { it.name == name }?.label.orEmpty()).ifEmpty { plainText(name) }

fun AutoRule.summary(autos: Autos, names: AutoNames): String {
    val fields = autos.fieldsOf(on)
    val starts = "When " + on.map { autos.triggerWord(it).lowerFirst() }.either().ifEmpty { "nothing happens" }
    val tests = `when`.joinToString(" and ") { it.words(fields) }
    val acts = `do`.joinToString(", then ") { it.words(autos, names) }.ifEmpty { "do nothing" }
    return listOfNotNull(
        starts,
        "if $tests".takeIf { tests.isNotEmpty() },
        wait?.takeIf { it > 0 }?.let { "once nothing has changed for ${spanWord(it)}" },
        if (start == AUTO_TAP) "ask me first, then $acts" else acts,
    ).joinToString(", ")
}

private val YES_OR_NO = setOf("yes", "no")

private fun AutoTest.words(fields: List<AutoField>): String {
    val asked = fields.firstOrNull { it.name == field }
    if (asked?.values?.toSet() == YES_OR_NO && value in YES_OR_NO && (`is` == "is" || `is` == "not")) {
        val so = (value == "yes") == (`is` == "is")
        if (field == "ok") return if (so) "it succeeded" else "it failed"
        return (if (so) "" else "not ") + fields.word(field).lowerFirst()
    }
    val wanted = value.split(',').map { plainText(it) }.filter { it.isNotEmpty() }.either()
    val how = when (`is`) {
        "is", "like" -> "is"
        "not" -> "is not"
        "has" -> "contains"
        else -> plainText(`is`)
    }
    return "${fields.word(field).lowerFirst()} $how ${wanted.ifEmpty { "empty" }}"
}

fun AutoAct.words(autos: Autos, names: AutoNames): String = when (act) {
    ACT_NOTIFY -> "notify me"

    ACT_RUN -> listOfNotNull(
        "run ${displayFilled(args)}",
        "on ${if (node.isNullOrEmpty()) "a machine you choose" else plainText(names.machine(node))}",
        cwd?.let { "in ${plainText(it)}" },
    ).joinToString(" ")

    ACT_PROMPT -> "prompt ${if (pane.isNullOrEmpty()) "a session you choose" else plainText(names.pane(pane))}: ${plainText(text.orEmpty())}"

    else -> autos.actWord(act).lowerFirst()
}

fun Autos.actWord(name: String): String = plainText(actions.firstOrNull { it.name == name }?.label.orEmpty()).ifEmpty { plainText(name) }

fun displayFilled(args: List<String>): String = args.joinToString(" ") { if (FILL.matches(it)) it else displayArgv(listOf(it)) }

fun spanWord(seconds: Int): String {
    val (size, unit) = listOf(86_400 to "day", 3_600 to "hour", 60 to "minute", 1 to "second").first { seconds % it.first == 0 }
    val n = seconds / size
    return if (n == 1) "1 $unit" else "$n ${unit}s"
}

// How many of a rule's may be going together, where that is not the one after another it starts as.
fun AutoRule.togetherWord(): String? = when (atOnce) {
    null, 1 -> null
    0 -> "All at once"
    else -> "Up to $atOnce at once"
}

// Why something has not started yet. `next` is whether nothing of the same rule is before it.
fun AutoQueued.whyWord(next: Boolean, now: Double): String = when (why) {
    "wait" -> dueWord(due, now)
    "turn" -> if (next) "next in turn" else "waiting its turn"
    "offline" -> "waiting for ${on?.let(::plainText)?.ifEmpty { null } ?: "its machine"} to come back"
    "paused" -> "waiting until automations are on again"
    else -> plainText(why)
}

private fun dueWord(due: Long?, now: Double): String {
    val left = (due ?: return "waiting for it to settle") - (now / 1000).toLong()
    val minutes = (left + 59) / 60
    return when {
        left <= 0 -> "any moment now"
        minutes < 60 -> "in $minutes min"
        minutes % 60 == 0L -> "in ${minutes / 60} h"
        else -> "in ${minutes / 60} h ${minutes % 60} min"
    }
}

// What came of a press that could not start it at once.
fun queuedWord(why: String): String = when (why) {
    "wait" -> "it starts once it settles"
    "turn" -> "it starts after the ones before it"
    "offline" -> "it starts when its machine comes back"
    "paused" -> "it starts when automations are on again"
    else -> plainText(why)
}

fun outcomeWord(outcome: String): String = when (outcome) {
    "done" -> "Done"
    "failed" -> "Failed"
    "unknown" -> "Nobody can tell whether it worked"
    "skipped" -> "Skipped"
    "dismissed" -> "You said not now"
    else -> plainText(outcome).upperFirst()
}

fun sourceWord(source: String): String = when (source) {
    "pr" -> "Pull requests"
    "agent" -> "Agents"
    "session" -> "Sessions"
    "run" -> "Commands"
    "machine" -> "Machines"
    "container" -> "Containers"
    "script" -> "Scripts"
    "" -> "Other"
    else -> plainText(source).upperFirst()
}

fun thingWord(source: String): String = when (source) {
    "pr" -> "pull request"
    "agent", "session" -> "session"
    "machine" -> "machine"
    "container" -> "container"
    else -> "one"
}

private fun List<String>.either(): String = if (size < 2) joinToString() else dropLast(1).joinToString(", ") + " or " + last()

// A label that opens with an abbreviation or a name keeps its capitals.
private fun String.lowerFirst(): String = if (getOrNull(1)?.isUpperCase() == true) this else replaceFirstChar(Char::lowercase)

private fun String.upperFirst(): String = replaceFirstChar(Char::uppercase)
