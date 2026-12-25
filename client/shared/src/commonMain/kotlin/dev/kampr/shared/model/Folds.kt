package dev.kampr.shared.model

import androidx.compose.runtime.Immutable

@Immutable
data class Fold(val key: String, val openByDefault: Boolean) {
    companion object {
        val Stopped = Fold("stopped", false)
        val Resume = Fold("resume", true)
        val Quiet = Fold("quiet", false)

        // One agent's runs on a machine (docs/28). Folded until opened: an agent that runs a
        // command a minute would otherwise bury the machine's list under one row each.
        fun agents(grant: String, label: String?): Fold = Fold(AGENTS + clean(grant) + UNIT + clean(label.orEmpty()), false)

        private const val UNIT = '\u001f'
        private const val AGENTS = "agents" + UNIT

        // A tab or a newline is the encoding's own separator, and a label is a path anybody named.
        private fun clean(text: String) = text.replace('\t', ' ').replace('\n', ' ')

        fun known(key: String): Boolean = key == Stopped.key || key == Resume.key || key == Quiet.key || key.startsWith(AGENTS)
    }
}

// Which of a host's lists is showing. Terminals is always there; the other two only on a host that
// has something in them.
enum class Area(val key: String) {
    Terminals("terminals"),
    Containers("docker"),
    Background("background"),
}

fun NodeGroup.areas(): List<Area> = listOfNotNull(
    Area.Terminals,
    Area.Containers.takeIf { node.containers.isNotEmpty() || node.docker == false },
    Area.Background.takeIf { background.isNotEmpty() },
)

// Per device and per node: what the operator has opened, and which list they last picked.
@Immutable
data class Folds(private val set: Map<String, Boolean> = emptyMap(), private val picked: Map<String, Area> = emptyMap()) {
    fun open(node: String, fold: Fold): Boolean = set[keyOf(node, fold.key)] ?: fold.openByDefault

    fun with(node: String, fold: Fold, open: Boolean): Folds = copy(set = set + (keyOf(node, fold.key) to open))

    fun area(group: NodeGroup): Area = picked[group.node.id]?.takeIf { it in group.areas() } ?: Area.Terminals

    fun showing(node: String, area: Area): Folds = copy(picked = picked + (node to area))

    fun encode(): String = (
        set.entries.map { (key, open) -> "$key\t${if (open) 1 else 0}" } +
            picked.entries.map { (node, area) -> "${keyOf(node, AREA)}\t${area.key}" }
        ).joinToString("\n")

    companion object {
        private const val AREA = "area"

        // A node id never holds a tab, so it separates the three fields.
        private fun keyOf(node: String, what: String) = "$node\t$what"

        fun decode(text: String?): Folds {
            val lines = text.orEmpty().lines().map { it.split('\t') }.filter { it.size == 3 }
            return Folds(
                lines.filter { Fold.known(it[1]) }
                    .associate { keyOf(it[0], it[1]) to (it[2] == "1") },
                lines.filter { it[1] == AREA }
                    .mapNotNull { parts -> Area.entries.firstOrNull { it.key == parts[2] }?.let { parts[0] to it } }
                    .toMap(),
            )
        }
    }
}
