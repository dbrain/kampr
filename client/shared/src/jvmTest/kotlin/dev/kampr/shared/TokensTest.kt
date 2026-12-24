package dev.kampr.shared

import dev.kampr.shared.model.tokensAt
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val TOKENS = "crates/kampr-tui/tests/fixtures/tokens.txt"

class TokensTest {
    private val rows = generateSequence(File(".").absoluteFile) { it.parentFile }.map { File(it, TOKENS) }.first { it.isFile }.readLines()

    @Test
    fun everyPressInTheSharedFixtureTakesWhatItSays() {
        var line = ""
        val wrong = mutableListOf<String>()
        var pressed = 0
        for (row in rows) {
            if (row.startsWith("> ")) line = row.removePrefix("> ")
            if (row.isEmpty() || row.startsWith("> ") || row.startsWith("#")) continue
            val fields = row.split('\t')
            val quiet = fields[1].startsWith("-") && !fields[1].startsWith("--")
            val got = tokensAt(line, line.indexOf(fields[0])) ?: error("nothing at $row")
            pressed++
            if (got.steps[got.best].text != fields[1].let { if (quiet) it.drop(1) else it } || got.offers == quiet) {
                wrong += "$row\n   got ${got.steps[got.best].text} offers ${got.offers}"
            }
            val steps = got.steps.joinToString(" | ") { it.text }
            if (fields.size > 2 && fields[2] != steps) wrong += "$row\n   got $steps"
        }
        assertTrue(pressed > 40, "$pressed")
        assertEquals(emptyList(), wrong)
    }
}
