package dev.kampr.conversation.diff

import kotlin.test.Test
import kotlin.test.assertEquals

private val GIT_DIFF = """
    diff --git a/notes.md b/notes.md
    index 1111111..2222222 100644
    --- a/notes.md
    +++ b/notes.md
    @@ -3,5 +3,6 @@ heading
     kept
    -gone one
    -gone two
    -gone three
    +came one
    +came two
     still here
    +brand new
    \ No newline at end of file
""".trimIndent()

private fun SplitRow.shape(): String = (this as SplitRow.Pair).run { "${left?.old ?: "_"}:${left?.text ?: ""}|${right?.new ?: "_"}:${right?.text ?: ""}" }

private fun sideBySide(diff: String) = splitRows(parsePatch(diff))

private fun hunk(range: String, context: String = "") = SplitRow.Whole(PatchRow.Hunk(range, context))

class PatchTest {
    @Test
    fun removedAndAddedRunsPairLineByLineWithEachSideNumberedFromTheHunk() {
        val rows = sideBySide(GIT_DIFF)
        assertEquals(hunk("-3,5 +3,6", "heading"), rows.first(), "the header lines before the hunk leaked in")
        assertEquals(
            listOf(
                "3:kept|3:kept",
                "4:gone one|4:came one",
                "5:gone two|5:came two",
                "6:gone three|_:",
                "7:still here|6:still here",
                "_:|7:brand new",
            ),
            rows.drop(1).map { it.shape() },
        )
    }

    @Test
    fun aChangeOnOneSideOnlyLeavesTheOtherSideBlankRatherThanMisaligned() {
        val rows = sideBySide("@@ -1,2 +1,0 @@\n-a\n-b\n@@ -9 +7,2 @@\n+c\n+d\n")
        assertEquals(
            listOf("1:a|_:", "2:b|_:"),
            rows.subList(1, 3).map { it.shape() },
        )
        assertEquals(hunk("-9 +7,2"), rows[3])
        assertEquals(listOf("_:|7:c", "_:|8:d"), rows.drop(4).map { it.shape() })
    }

    @Test
    fun aDiffWithNoHunksHasNoRows() {
        assertEquals(emptyList(), sideBySide(""))
        assertEquals<List<PatchRow>>(listOf(PatchRow.Note("new file mode 100644")), parsePatch("diff --git a/x b/x\nnew file mode 100644\n"))
    }

    @Test
    fun changesAreCountedOnlyInsideHunks() {
        assertEquals(DiffCounts(added = 3, removed = 3), diffCounts(GIT_DIFF), "the ---/+++ header lines were counted")
    }

    private fun lines(diff: String) = parsePatch(diff).map { row ->
        when (row) {
            is PatchRow.Line -> "${row.old ?: "_"} ${row.new ?: "_"} ${row.kind.sign}${row.text}"
            is PatchRow.Hunk -> "@ ${row.context}"
            is PatchRow.Note -> "# ${row.text}"
        }
    }

    @Test
    fun aRemovedLineThatLooksLikeAHeaderIsStillALine() {
        val body = "@@ -1,2 +1,2 @@\n--- old comment\n+++ new\n -- kept\n"
        assertEquals(listOf("@ ", "1 _ --- old comment", "_ 1 +++ new", "2 2  -- kept"), lines(body))
        assertEquals(listOf("@ f", "_ _ --- old comment", "_ _ +-- new"), lines("@@ f\n--- old comment\n+-- new"))
    }

    @Test
    fun aLineTooLongToDrawIsShownWhereItChanged() {
        val pad = "x".repeat(50_000)
        val (was, became) = focused("$pad one $pad", "$pad two $pad")
        assertEquals("… " + "x".repeat(199) + " one " + "x".repeat(199) + " … 49801 more characters", was)
        assertEquals(was.replace("one", "two"), became)
        assertEquals("short" to "x", focused("short", "x"))
        val (alone, none) = focused(pad, null)
        assertEquals("x".repeat(4_000) + " … 46000 more characters" to null, alone to none)
    }

    @Test
    fun whatANodeLeftOutOfAPatchIsSaid() {
        assertEquals(listOf("@ ", "1 _ -a", "# 98 more lines not shown"), lines("@@ -1,50 +1,50 @@\n-a\n\\ 98 more lines not shown\n"))
    }

    @Test
    fun anEnvelopeNamesItsFilesAndItsHunksHaveNoNumbers() {
        val patch = "*** Begin Patch\n*** Update File: a.rs\n@@ fn go()\n x\n-a\n+b\n*** Add File: c.rs\n+new\n*** End Patch"
        assertEquals(listOf("# Update File: a.rs", "@ fn go()", "_ _  x", "_ _ -a", "_ _ +b", "# Add File: c.rs", "_ _ +new"), lines(patch))
    }

    @Test
    fun aPatchOfTwoFilesStartsTheSecondOnesNumbersAgain() {
        val one = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -5 +5 @@\n-a\n+b\n"
        assertEquals(listOf("@ ", "5 _ -a", "_ 5 +b", "@ ", "5 _ -a", "_ 5 +b"), lines(one + one))
    }

    @Test
    fun whatChangedInALineIsMarkedAndALineRewrittenIsNot() {
        for ((case, want) in listOf(
            ("val a = one(1)" to "val a = two(1)") to listOf("two"),
            ("a, b" to "a, b, c") to listOf(", c"),
            ("same" to "same") to emptyList(),
            ("    return x" to "  return x") to listOf("  "),
            ("import foo.bar" to "class Whole(val thing: Int)") to emptyList(),
            ("x = f(a, b)" to "y = f(b, a)") to listOf("y", "b", "a"),
        )) {
            val (was, became) = case
            assertEquals(want, changedIn(became, was).map { became.substring(it) }, "$was → $became")
        }
    }
}
