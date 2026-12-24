package dev.kampr.conversation.diff

import dev.kampr.shared.review.ReviewSide
import java.io.File
import java.nio.file.Files
import kotlin.io.path.createTempDirectory
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val NUMBERS = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n"

private class Repo(private val name: String, was: String?, now: String?) {
    private val dir: File = createTempDirectory("kampr-partial").toFile()
    private val file = File(dir, name)

    init {
        git("init", "-q")
        File(dir, "other").writeText("x\n")
        was?.let(file::writeText)
        git("add", "-A")
        git("commit", "-qm", "one")
        if (now == null) Files.delete(file.toPath()) else file.writeText(now)
    }

    fun write(text: String) = file.writeText(text)

    // A merge that conflicts exits 1, and that is the point of it.
    fun merge(branch: String) = git("merge", "-q", branch, exits = 1)

    fun git(vararg args: String, stdin: String = "", exits: Int = 0): String {
        val command = listOf("git", "-c", "user.email=t@example.com", "-c", "user.name=T", "-c", "core.autocrlf=false") + args
        val process = ProcessBuilder(command).directory(dir).redirectErrorStream(true).apply {
            environment()["GIT_CONFIG_GLOBAL"] = "/dev/null"
            environment()["GIT_CONFIG_NOSYSTEM"] = "1"
        }.start()
        process.outputStream.use { it.write(stdin.toByteArray()) }
        val said = process.inputStream.readBytes().decodeToString()
        assertEquals(exits, process.waitFor(), "${args.toList()}: $said\n$stdin")
        return said
    }

    val index: String get() = git("show", ":$name")
    val worktree: String get() = file.readText()

    fun <T> use(block: Repo.() -> T): T = try {
        block()
    } finally {
        dir.deleteRecursively()
    }
}

// The lines a reader picks, by what the patch shows of them.
private fun picked(patch: String, vararg said: String): (ReviewSide, Int) -> Boolean {
    val lines = parsePatch(patch).filterIsInstance<PatchRow.Line>().filter { it.kind != LineKind.Context && "${it.kind.sign}${it.text.trimEnd('\r')}" in said }
    assertTrue(lines.isNotEmpty(), "${said.toList()} is not in\n$patch")
    return { side, number -> lines.any { if (side == ReviewSide.Old) it.kind == LineKind.Removed && it.old == number else it.kind == LineKind.Added && it.new == number } }
}

private class Case(val name: String, val was: String, val now: String, val picked: List<String>, val staged: String, val left: String)

class PartialPatchTest {
    private val edited = NUMBERS.replace("2\n3\n", "two\nmore\n3\n").replace("13\n", "thirteen\n")

    private val cases = listOf(
        Case("one added line of a replacement", NUMBERS, edited, listOf("+more"), NUMBERS.replace("2\n3\n", "2\nmore\n3\n"), edited.replace("more\n", "")),
        Case("the second hunk", NUMBERS, edited, listOf("-13", "+thirteen"), NUMBERS.replace("13\n", "thirteen\n"), edited.replace("thirteen\n", "13\n")),
        Case(
            "lines of two hunks",
            NUMBERS,
            edited,
            listOf("-2", "+thirteen"),
            NUMBERS.replace("\n2\n", "\n").replace("13\n", "13\nthirteen\n"),
            edited.replace("two\nmore\n", "2\ntwo\nmore\n").replace("thirteen\n", ""),
        ),
        Case("everything", NUMBERS, edited, listOf("-2", "+two", "+more", "-13", "+thirteen"), edited, NUMBERS),
        Case("a line after one that ended the file bare", "a\nb", "a\nb\nc\nd", listOf("+c"), "a\nb\nc\n", "a\nb\nd"),
        Case("a bare last line", "a\nb\n", "a\nc", listOf("+c"), "a\nb\nc", "a\n"),
        Case("a removal that ended the file bare", "a\ny", "a\nz\nx", listOf("-y"), "a\n", "a\ny\nz\nx"),
        Case("carriage returns", "a\r\nb\r\n", "a\r\nc\r\nd\r\n", listOf("+d"), "a\r\nb\r\nd\r\n", "a\r\nc\r\n"),
        Case("an emptied file", "a\nb\n", "", listOf("-a"), "b\n", "a\n"),
    )

    @Test
    fun gitTakesThePickedLinesAndNoOthers() {
        for (case in cases) {
            Repo("a file.txt", case.was, case.now).use {
                val patch = git("diff")
                val pick = picked(patch, *case.picked.toTypedArray())
                val some = partialPatch(patch, ReviewSide.Old, pick) ?: error(case.name)
                git("apply", "--cached", "-", stdin = some)
                assertEquals(case.staged, index, "${case.name}, staged\n$some")

                git("add", "-A")
                val back = partialPatch(patch, ReviewSide.New, pick) ?: error(case.name)
                git("apply", "--cached", "--reverse", "-", stdin = back)
                assertEquals(case.left, index, "${case.name}, unstaged\n$back")
                git("apply", "--reverse", "-", stdin = back)
                assertEquals(case.left, worktree, "${case.name}, discarded\n$back")
            }
        }
    }

    @Test
    fun partOfANewOrARemovedFileLeavesItThere() {
        Repo("né w", null, "a\nb\n").use {
            git("add", "-A")
            val patch = git("diff", "--cached")
            val back = partialPatch(patch, ReviewSide.New, picked(patch, "+b")) ?: error(patch)
            git("apply", "--cached", "--reverse", "-", stdin = back)
            assertEquals("a\n", index, back)
            val rest = git("diff", "--cached")
            git("apply", "--cached", "--reverse", "-", stdin = partialPatch(rest, ReviewSide.New, picked(rest, "+a")) ?: error(rest))
            assertEquals("other\n", git("ls-files"))
        }
        Repo("gone", "a\nb\n", null).use {
            val patch = git("diff")
            git("apply", "--cached", "-", stdin = partialPatch(patch, ReviewSide.Old, picked(patch, "-a")) ?: error(patch))
            assertEquals("b\n", index)
        }
    }

    @Test
    fun nothingPickedIsNoPatch() = Repo("a", "1\n", "2\n").use { assertNull(partialPatch(git("diff"), ReviewSide.Old) { _, _ -> false }) }

    @Test
    fun theLinesBetweenHunksOpenFromEitherSideOfTheFile() = Repo("a", (1..80).joinToString("") { "l$it\n" }, ((1..80) - 5 - 60).joinToString("") { "l$it\n" }).use {
        val rows = parsePatch(git("diff"))
        assertEquals(listOf(Gap(0, 1), Gap(1, 48), Gap(2, null)), gapsOf(rows))
        val sides = listOf(WholeFile(ReviewSide.New, worktree.trimEnd().lines()), WholeFile(ReviewSide.Old, git("show", "HEAD:a").trimEnd().lines()))
        for (file in sides) {
            val gaps = gapsOf(rows, file)
            assertEquals(Gap(2, 17), gaps[2], "${file.side}")
            assertEquals(listOf(1, 20, 17), gaps.map { gap -> openMore(gap, 0) })
            assertEquals(48, openMore(gaps[1], 20))
            val open = openGaps(rows, file, mapOf(0 to 1, 1 to 20, 2 to 17)).filterIsInstance<PatchRow.Line>()
            assertTrue(open.all { line -> line.text == "l${line.old ?: return@all false}" }, "${file.side}: $open")
            assertEquals("l1", open.first().text)
            assertEquals("l80" to 78, open.last().let { line -> line.text to line.new })
            assertEquals(rows.filterIsInstance<PatchRow.Line>().size + 38, open.size)
        }
    }

    @Test
    fun aConflictReadsAgainstThisBranchsSide() = Repo("a", "1\n2\n3\n", "1\nours\n3\n").use {
        git("commit", "-qam", "ours")
        git("checkout", "-qb", "other", "HEAD~1")
        write("1\ntheirs\n3\n")
        git("commit", "-qam", "theirs")
        git("checkout", "-q", "-")
        merge("other")
        val lines = parsePatch(againstOurs(git("diff"))).filterIsInstance<PatchRow.Line>()
        assertEquals(worktree.trimEnd().lines(), lines.filter { it.kind != LineKind.Removed }.map { it.text })
        assertEquals((1..7).toList(), lines.mapNotNull { it.new })
        assertEquals(listOf("1", "ours", "3"), lines.filter { it.kind != LineKind.Added }.map { it.text })
    }

    @Test
    fun aHunkThatReachesTheEndHasNothingUnderIt() = Repo("a", NUMBERS, NUMBERS + "15\n").use {
        assertEquals(0, gapsOf(parsePatch(git("diff"))).last().size)
    }
}
