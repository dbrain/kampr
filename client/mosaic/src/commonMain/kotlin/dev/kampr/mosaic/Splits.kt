package dev.kampr.mosaic

import androidx.compose.runtime.Immutable
import dev.kampr.shared.model.TILE_WHOLE

private const val MAX_KEPT = 24

// What a set of dividers belongs to: one tab by its group, the grid by its shape, the phone's pair
// by the way it is held. `panes` is what they were dragged between, and a drag between anything
// else is not this one.
@Immutable
data class SplitPlace(val scope: String, val panes: String)

@Immutable
private data class Kept(val panes: String, val ratios: Map<String, Int>)

// Where this device put the dividers, as shares and never as pixels. Nothing here is sent anywhere.
@Immutable
class Splits private constructor(private val kept: Map<String, Kept>) {
    constructor() : this(emptyMap())

    fun ratio(place: SplitPlace, path: String): Int? = kept[place.scope]?.takeIf { it.panes == place.panes }?.ratios?.get(path)

    fun with(place: SplitPlace, path: String, ratio: Int?): Splits {
        val held = kept[place.scope]?.takeIf { it.panes == place.panes }?.ratios.orEmpty()
        val next = if (ratio == null) held - path else held + (path to ratio)
        val rest = kept - place.scope
        if (next.isEmpty()) return Splits(rest)
        return Splits((rest + (place.scope to Kept(place.panes, next))).entries.toList().takeLast(MAX_KEPT).associate { it.key to it.value })
    }

    fun without(scope: (String) -> Boolean): Splits = Splits(kept.filterKeys { !scope(it) })

    fun encode(): String = kept.entries.sortedBy { it.key }.joinToString("\n") { (scope, it) ->
        listOf(scope, it.panes, it.ratios.entries.sortedBy { r -> r.key }.joinToString(",") { r -> "${r.key}=${r.value}" }).joinToString("\t")
    }

    override fun equals(other: Any?): Boolean = other is Splits && other.kept == kept

    override fun hashCode(): Int = kept.hashCode()

    companion object {
        fun decode(saved: String?): Splits = Splits(
            saved.orEmpty().split("\n").mapNotNull { line ->
                val (scope, panes, ratios) = line.split("\t").takeIf { it.size == 3 } ?: return@mapNotNull null
                val read = ratios.split(",").mapNotNull { one ->
                    one.substringAfter("=").toIntOrNull()?.takeIf { it in 1 until TILE_WHOLE }?.let { one.substringBefore("=") to it }
                }.toMap()
                if (read.isEmpty()) null else scope to Kept(panes, read)
            }.toMap(),
        )
    }
}

private const val GRID = "grid "
private const val PAIR = "pair "

// The panes sorted, because reordering the grid moves what is in the cells and not the cells.
fun gridPlace(shape: MosaicShape, panes: List<String>): SplitPlace = SplitPlace(GRID + shape.perRow.joinToString("."), panes.sorted().joinToString(" "))

fun tabPlace(group: String, outline: String): SplitPlace = SplitPlace(group, outline)

fun pairPlace(landscape: Boolean): SplitPlace = SplitPlace(PAIR + if (landscape) "across" else "down", "")

internal fun isGrid(scope: String): Boolean = scope.startsWith(GRID)
