package dev.kampr.shared.model

import dev.kampr.shared.util.displayArgv
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.ACT_NOTIFY
import dev.kampr.shared.wire.ACT_PROMPT
import dev.kampr.shared.wire.ACT_RUN
import dev.kampr.shared.wire.AUTO_TAP
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoField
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
        if (start == AUTO_TAP) "ask me first, then $acts" else acts,
    ).joinToString(", ")
}

private fun AutoTest.words(fields: List<AutoField>): String {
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
        node?.let { "on ${plainText(names.machine(it))}" },
        cwd?.let { "in ${plainText(it)}" },
    ).joinToString(" ")

    ACT_PROMPT -> "prompt ${pane?.let { plainText(names.pane(it)) } ?: "a session"}: ${plainText(text.orEmpty())}"

    else -> autos.actWord(act).lowerFirst()
}

fun Autos.actWord(name: String): String = plainText(actions.firstOrNull { it.name == name }?.label.orEmpty()).ifEmpty { plainText(name) }

fun displayFilled(args: List<String>): String = args.joinToString(" ") { if (FILL.matches(it)) it else displayArgv(listOf(it)) }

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
    "run" -> "Commands"
    "machine" -> "Machines"
    "container" -> "Containers"
    "script" -> "Scripts"
    "" -> "Other"
    else -> plainText(source).upperFirst()
}

fun thingWord(source: String): String = when (source) {
    "pr" -> "pull request"
    "agent" -> "session"
    "machine" -> "machine"
    "container" -> "container"
    else -> "one"
}

private fun List<String>.either(): String = if (size < 2) joinToString() else dropLast(1).joinToString(", ") + " or " + last()

// A label that opens with an abbreviation or a name keeps its capitals.
private fun String.lowerFirst(): String = if (getOrNull(1)?.isUpperCase() == true) this else replaceFirstChar(Char::lowercase)

private fun String.upperFirst(): String = replaceFirstChar(Char::uppercase)
