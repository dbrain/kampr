package dev.kampr.desktop

import java.awt.Insets
import java.awt.Rectangle
import java.nio.file.Files
import kotlin.io.path.exists
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class DropDownTest {
    private val dir = Files.createTempDirectory("kampr-dropdown")
    private val socket = dir.resolve("kampr-desktop.sock")
    private val opened = mutableListOf<AutoCloseable>()

    @AfterTest
    fun cleanup() {
        opened.forEach { it.close() }
        dir.toFile().deleteRecursively()
    }

    @Test
    fun the_window_hangs_from_the_top_of_the_usable_screen() {
        val cases = listOf(
            Triple(Rectangle(0, 0, 2000, 1000), Insets(0, 0, 0, 0), Rectangle(0, 0, 2000, 500)),
            Triple(Rectangle(0, 0, 2000, 1000), Insets(40, 0, 0, 0), Rectangle(0, 40, 2000, 480)),
            Triple(Rectangle(2000, 0, 1600, 900), Insets(0, 0, 48, 0), Rectangle(2000, 0, 1600, 426)),
        )
        for ((screen, insets, expected) in cases) {
            assertEquals(expected, dropDownBounds(screen, insets, DropDownSize(width = 100, height = 50)))
        }
        assertEquals(
            Rectangle(200, 0, 1600, 700),
            dropDownBounds(Rectangle(0, 0, 2000, 1000), Insets(0, 0, 0, 0), DropDownSize(width = 80, height = 70)),
        )
    }

    @Test
    fun a_toggle_shows_a_hidden_window_raises_an_unfocused_one_and_hides_a_focused_one() {
        assertEquals(ToggleAction.Show, toggleAction(visible = false, focused = false))
        assertEquals(ToggleAction.Raise, toggleAction(visible = true, focused = false))
        assertEquals(ToggleAction.Hide, toggleAction(visible = true, focused = true))
    }

    @Test
    fun the_size_is_read_from_flags_then_the_environment_and_out_of_range_falls_back() {
        assertEquals(DropDownSize(100, 50), DropDownSize.from(emptyArray(), emptyMap()))
        assertEquals(DropDownSize(70, 40), DropDownSize.from(emptyArray(), mapOf("KAMPR_DROPDOWN_WIDTH" to "70", "KAMPR_DROPDOWN_HEIGHT" to "40")))
        assertEquals(DropDownSize(100, 50), DropDownSize.from(emptyArray(), mapOf("KAMPR_DROPDOWN_WIDTH" to "0", "KAMPR_DROPDOWN_HEIGHT" to "wide")))
        assertEquals(
            DropDownSize(80, 65),
            DropDownSize.from(arrayOf("--dropdown", "--height=65", "--width=80"), mapOf("KAMPR_DROPDOWN_HEIGHT" to "40")),
        )
        assertEquals(DropDownSize(100, 40), DropDownSize.from(arrayOf("--height=101"), mapOf("KAMPR_DROPDOWN_HEIGHT" to "40")))
    }

    @Test
    fun the_launch_flags_choose_the_mode() {
        assertEquals(Launch.Window, Launch.parse(emptyArray()))
        assertEquals(Launch.DropDown(shown = false), Launch.parse(arrayOf("--dropdown")))
        assertEquals(Launch.Toggle, Launch.parse(arrayOf("--toggle")))
    }

    @Test
    fun a_second_instance_hands_its_toggle_to_the_first() {
        val toggles = java.util.concurrent.LinkedBlockingQueue<Unit>()
        val first = assertNotNull(SingleInstance.claim(socket) { toggles.put(Unit) }).also(opened::add)
        assertNull(SingleInstance.claim(socket) { error("a second instance must not serve") })
        assertTrue(SingleInstance.sendToggle(socket))
        assertNotNull(toggles.poll(5, java.util.concurrent.TimeUnit.SECONDS))
        first.close()
        opened.remove(first)
        assertFalse(socket.exists())
        assertFalse(SingleInstance.sendToggle(socket))
    }

    @Test
    fun a_socket_left_by_a_dead_instance_is_taken_over() {
        Files.createFile(socket)
        assertFalse(SingleInstance.sendToggle(socket))
        assertNotNull(SingleInstance.claim(socket) {}).also(opened::add)
    }
}
