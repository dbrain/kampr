package dev.kampr.conversation.diff

private val COMBINED = Regex("""^@@@ (-\S+) -\S+ (\+\S+) @@@(.*)$""")

// What git shows of a file in conflict has a column of signs for each side of the merge. Read as
// what the file holds against this branch's side, which is the first: a line only the other side
// had is in neither.
fun againstOurs(patch: String): String {
    var inside = false
    return patch.lineSequence().mapNotNull { line ->
        val hunk = COMBINED.find(line)
        when {
            hunk != null -> {
                inside = true
                val (ours, now, context) = hunk.destructured
                "@@ $ours $now @@$context"
            }

            !inside || line.length < 2 || line.startsWith('\\') -> line

            line.startsWith(" -") -> null

            else -> line.take(1) + line.drop(2)
        }
    }.joinToString("\n")
}
