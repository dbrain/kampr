package dev.kampr.shared.model

import dev.kampr.shared.wire.Autos

internal val FILL = Regex("\\{[a-z0-9_]+\\}")

// What every one of these triggers can fill in: one that only some carry would leave a hole.
fun Autos.fills(on: List<String>): List<String> {
    val carried = on.mapNotNull(::trigger).map { trigger -> trigger.fields.map { it.name } }
    val first = carried.firstOrNull() ?: return emptyList()
    return first.filter { name -> name in fills && carried.all { name in it } }
}

// The fields named in a text that would not be filled in. Braces round anything else stay as typed.
fun Autos.unfilled(text: String, on: List<String>): List<String> {
    val known = triggers.flatMap { it.fields }.mapTo(HashSet()) { it.name }
    val filled = fills(on)
    return FILL.findAll(text).map { it.value }.filter { it.trim('{', '}') in known && it.trim('{', '}') !in filled }.distinct().toList()
}
