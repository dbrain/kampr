package dev.kampr.shared.review

import dev.kampr.shared.util.plainLines
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.BranchPull
import dev.kampr.shared.wire.PullCheck
import dev.kampr.shared.wire.PullNote
import dev.kampr.shared.wire.PullSaid
import dev.kampr.shared.wire.PullThread

val PullThread.where: String get() {
    val path = plainText(path)
    val last = line ?: return path
    val first = from?.takeIf { it < last } ?: return "$path:$last"
    return "$path:$first-$last"
}

val PullNote.where: String get() = listOfNotNull(plainText(path).ifEmpty { null }, line?.toString()).joinToString(":")

val PullSaid.verdict: String get() = plainText(who) + when (how) {
    "approved" -> " approved"
    "changes" -> " asked for changes"
    "commented", null -> " commented"
    else -> " ${plainText(how)}"
}

private val PullThread.place: String get() = where + when {
    side != "old" || line == null -> ""
    (from ?: line) < line -> " (removed lines)"
    else -> " (removed line)"
}

// docs/37 §8: the same message from every client.
fun BranchPull.message(things: List<PullThing>, note: String): String = buildList {
    add("From pull request #$number (${plainText(url)}), ${if (things.size == 1) "1 thing" else "${things.size} things"}:")
    things.forEachIndexed { at, thing -> add("${at + 1}. ${written(thing)}") }
    if (note.isNotBlank()) add(note.trim())
}.joinToString("\n\n")

private fun written(thing: PullThing): String = when (thing) {
    is PullThing.Thread -> thing.thread.written()
    is PullThing.Said -> quoting(thing.said.verdict, plainLines(thing.said.text))
    is PullThing.Check -> thing.check.written()
}

private fun PullThread.written(): String {
    val first = said.firstOrNull() ?: return where
    return (listOf(quoting("$place, ${plainText(first.who)} wrote", plainLines(first.text))) + said.drop(1).map { quoting("${plainText(it.who)} answered", plainLines(it.text)) })
        .joinToString("\n\n")
}

private fun PullCheck.written(): String {
    val said = (listOfNotNull(summary) + notes.map { note -> listOf(note.where, note.text).filter { it.isNotEmpty() }.joinToString(": ") })
        .map(::plainLines).filter { it.any(String::isNotEmpty) }.flatten()
    val failed = "The check \"${plainText(name)}\" failed"
    return quoted(url?.let { "$failed: ${plainText(it)}" } ?: "$failed${if (said.any { it.isNotEmpty() }) ":" else "."}", said)
}

private fun quoting(who: String, lines: List<String>): String = quoted(who + if (lines.any { it.isNotEmpty() }) ":" else ".", lines)

private fun quoted(head: String, lines: List<String>): String = (listOf(head) + lines.takeIf { said -> said.any { it.isNotEmpty() } }.orEmpty().map { "> $it".trimEnd() }).joinToString("\n")
