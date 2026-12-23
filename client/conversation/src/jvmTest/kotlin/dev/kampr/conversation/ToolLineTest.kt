package dev.kampr.conversation

import dev.kampr.conversation.diff.DiffCounts
import dev.kampr.shared.wire.Block
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class ToolLineTest {
    @Test
    fun aCallIsSaidByWhatItDidAndAnUnknownOneByItsOwnName() {
        val said = mapOf(
            "Read" to "Read", "read_file" to "Read", "Edit" to "Edited", "apply_patch" to "Edited",
            "Write" to "Wrote", "Bash" to "Ran", "exec_command" to "Ran", "Grep" to "Searched",
            "WebFetch" to "Looked up", "mcp__git__log" to "mcp__git__log",
        )
        assertEquals(said, said.mapValues { (name, _) -> toolVerb(Block.Tool(name, null, null, "done")) })
    }

    // "Ran" beside a call still in flight, or one that failed, is a claim about something that did
    // not happen.
    @Test
    fun aCallThatHasNotFinishedIsNotSaidToHave() {
        for (state in listOf(TOOL_RUNNING, TOOL_ERROR)) {
            assertEquals("Bash", toolVerb(Block.Tool("Bash", "ls", null, state)))
        }
    }

    @Test
    fun aDiffIsCountedByItsChangedLinesAndNotItsHeader() {
        val diff = Block.Diff("a.md", "--- a.md\n+++ a.md\n@@ -1 +1,2 @@\n-old\n+new\n+more\n kept")
        assertEquals(DiffCounts(2, 1), diffTally(listOf(Block.Code(null, "+ not a diff"), diff)))
        assertNull(diffTally(listOf(Block.Code(null, "+x"))))
    }
}
