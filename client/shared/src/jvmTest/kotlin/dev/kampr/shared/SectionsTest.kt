package dev.kampr.shared

import dev.kampr.shared.model.Heat
import dev.kampr.shared.model.Rest
import dev.kampr.shared.model.Sections
import dev.kampr.shared.model.Session
import dev.kampr.shared.model.heatOf
import dev.kampr.shared.model.sectionsOf
import dev.kampr.shared.wire.Wire
import kotlinx.serialization.Serializable
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val SECTIONS = "crates/kampr-tui/tests/fixtures/sections.json"

@Serializable
private data class Listed(val id: String, val created: Long? = null, val changed: Long, val visited: Long? = null, val status: String)

@Serializable
private data class Told(val name: String, val sessions: List<Listed>, val held: List<String> = emptyList(), val rests: List<List<Long>>, val regulars: List<String>, val moved: List<String>, val quiet: List<String>)

class SectionsTest {
    private val cases = generateSequence(File(".").absoluteFile) { it.parentFile }
        .map { File(it, SECTIONS) }
        .first { it.isFile }
        .let { Wire.json.decodeFromString<List<Told>>(it.readText()) }

    @Test
    fun everyCaseInTheSharedFixtureLandsWhereItSays() {
        assertTrue(cases.any { it.rests.isNotEmpty() })
        for (case in cases) {
            val sessions = case.sessions.map { Session(it.id, it.created, it.changed, it.visited, it.status == "idle") }
            assertEquals(Sections(case.regulars, case.moved, case.quiet), sectionsOf(sessions, case.held, case.rests.map { (from, to) -> Rest(from, to) }), case.name)
        }
    }

    @Test
    fun aMarkCoolsWithTheTimeSinceItsSessionWasOpened() {
        val newest = 1_000_000L
        val heats = listOf(0L to Heat.Now, 4L to Heat.Now, 5L to Heat.Recent, 12L to Heat.Recent, 13L to Heat.Cold)
        for ((hours, heat) in heats) assertEquals(heat, heatOf(newest - hours * 3600, newest, emptyList()), "$hours h")
        assertEquals(Heat.Cold, heatOf(null, newest, emptyList()))
    }
}
