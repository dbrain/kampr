package dev.kampr.shared

import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.ui.Binding
import dev.kampr.shared.ui.COMMANDS
import dev.kampr.shared.ui.Chord
import dev.kampr.shared.ui.Command
import dev.kampr.shared.ui.CommandDeck
import dev.kampr.shared.ui.KeyBindings
import dev.kampr.shared.ui.KeyPlatform
import dev.kampr.shared.ui.PaletteTarget
import dev.kampr.shared.ui.chordOf
import dev.kampr.shared.ui.chordRefusal
import dev.kampr.shared.ui.commandItems
import dev.kampr.shared.ui.commandOf
import dev.kampr.shared.ui.paletteSearch
import dev.kampr.shared.ui.parseChord
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private val PC = KeyPlatform(mac = false, browser = true)
private val MAC = KeyPlatform(mac = true, browser = true)
private val APP = KeyPlatform(mac = false, browser = false)
private val MAC_APP = KeyPlatform(mac = true, browser = false)

private fun command(id: String): Command = assertNotNull(commandOf(id), id)

private fun chord(text: String): Chord = assertNotNull(parseChord(text), text)

private fun bindings(prefs: MemoryPrefs = MemoryPrefs(), platform: KeyPlatform = PC) = KeyBindings(prefs, platform)

class KeyBindingsTest {
    @Test
    fun everyCommandHasATitleAnIdOfItsOwnAndADefaultNothingElseNeeds() {
        assertEquals(COMMANDS.size, COMMANDS.map { it.id }.toSet().size, "two commands share an id")
        assertEquals(COMMANDS.size, COMMANDS.map { it.title }.toSet().size, "two commands share a title")
        assertTrue(COMMANDS.all { it.title.isNotBlank() })
        val defaults = COMMANDS.mapNotNull { it.default }
        assertEquals(defaults.size, defaults.toSet().size, "two commands share a default")
        for (platform in listOf(PC, MAC, APP, MAC_APP)) {
            for (command in COMMANDS) command.default?.let { assertNull(chordRefusal(it, platform), "${command.id} on $platform") }
        }
    }

    @Test
    fun everyCommandIsReachedByAKeyOrFromThePalette() {
        for (id in listOf("pane.next", "pane.previous", "pane.needs-you", "pane.last", "machine.next", "machine.previous", "session.new", "new.sheet", "view.toggle", "mosaic.open", "mosaic.left", "mosaic.right", "mosaic.up", "mosaic.down", "mosaic.zoom", "pane.close", "pane.rename", "pane.clear", "pane.split-right", "pane.split-down", "pane.find", "pane.files", "view.sidebar", "app.settings", "app.keys", "reply.focus", "agent.stop")) command(id)
        val deck = CommandDeck()
        for (command in COMMANDS) {
            val offered = paletteSearch(commandItems(deck), "> ${command.title}").any { it.target == PaletteTarget.Run(command) }
            if (command.act(deck) != null) assertTrue(offered, "${command.id} is in no list")
        }
    }

    @Test
    fun aChordIsWrittenReadAndSaidTheSameWay() {
        for (text in listOf("mod+k", "mod+shift+;", "alt+f4", "ctrl+shift+space", "mod+shift+\\", "f2")) assertEquals(text, chord(text).encode())
        for (text in listOf("", "mod+", "hyper+k", "mod+mod+k", "mod+nokey", "k+mod")) assertNull(parseChord(text), text)
        assertEquals("Ctrl+Shift+F", chord("mod+shift+f").label(PC))
        assertEquals("Cmd+Shift+F", chord("mod+shift+f").label(MAC))
    }

    @Test
    fun thePlatformsOwnKeyIsMod() {
        assertEquals(chord("mod+k"), chordOf("k", ctrl = true, meta = false, alt = false, shift = false, PC))
        assertNull(chordOf("k", ctrl = false, meta = true, alt = false, shift = false, PC), "Super is the window manager's")
        assertEquals(chord("mod+k"), chordOf("k", ctrl = false, meta = true, alt = false, shift = false, MAC))
        assertEquals(chord("ctrl+k"), chordOf("k", ctrl = true, meta = false, alt = false, shift = false, MAC))
    }

    @Test
    fun aKeyAProgramATextFieldOrTheBrowserNeedsIsRefusedAndSaysWhy() {
        val refused = listOf(
            Triple("mod+w", PC, "browser"), Triple("mod+t", PC, "browser"), Triple("mod+n", MAC, "browser"),
            Triple("mod+tab", PC, "browser"), Triple("mod+1", PC, "browser"), Triple("mod+9", MAC, "browser"),
            Triple("mod+shift+t", PC, "browser"), Triple("mod+shift+p", PC, "browser"), Triple("f11", PC, "browser"),
            Triple("mod+c", PC, "program"), Triple("mod+d", APP, "program"), Triple("mod+[", APP, "program"),
            Triple("mod+space", PC, "program"), Triple("mod+shift+-", PC, "program"), Triple("ctrl+c", MAC, "program"), Triple("alt+b", PC, "program"),
            Triple("mod+alt+b", MAC, "program"), Triple("a", PC, "typing"), Triple("shift+a", PC, "typing"),
            Triple("mod+shift+c", PC, "copies"), Triple("mod+shift+v", PC, "pastes"), Triple("mod+shift+k", PC, "clears"),
            Triple("mod+shift+z", PC, "redoes"), Triple("mod+shift+left", PC, "editing"), Triple("mod+c", MAC_APP, "editing"),
            Triple("mod+enter", PC, "editing"), Triple("mod+shift+3", MAC, "macOS"), Triple("mod+q", MAC_APP, "macOS"),
        )
        for ((text, platform, why) in refused) {
            assertTrue(chordRefusal(chord(text), platform).orEmpty().contains(why), "$text on $platform: ${chordRefusal(chord(text), platform)}")
            assertIs<Binding.Refused>(bindings(platform = platform).bind(command("pane.next"), chord(text)), text)
        }
        for ((text, platform) in listOf("mod+k" to PC, "mod+shift+h" to PC, "f2" to PC, "shift+f3" to APP, "mod+t" to MAC_APP, "mod+shift+t" to APP, "mod+j" to MAC, "ctrl+shift+e" to MAC)) {
            assertNull(chordRefusal(chord(text), platform), "$text on $platform")
        }
    }

    @Test
    fun onlyWhatWasChangedIsKeptAndItComesBack() {
        val prefs = MemoryPrefs()
        val keys = bindings(prefs)
        assertEquals(Binding.Done, keys.bind(command("pane.next"), chord("mod+shift+h")))
        keys.clear(command("pane.close"))
        assertEquals("""{"pane.next":"mod+shift+h","pane.close":""}""", prefs.get("keys"))

        val again = bindings(prefs)
        assertEquals(chord("mod+shift+h"), again.chord(command("pane.next")))
        assertNull(again.chord(command("pane.close")))
        assertEquals(command("pane.next"), again.commandFor(chord("mod+shift+h")))
        assertNull(again.commandFor(assertNotNull(command("pane.close").default)))

        again.reset(command("pane.close"))
        again.bind(command("pane.next"), assertNotNull(command("pane.next").default))
        assertNull(prefs.get("keys"), "a default is not a change")
        again.bind(command("pane.next"), chord("f2"))
        again.resetAll()
        assertFalse(again.anyChanged)
        assertNull(prefs.get("keys"))
    }

    @Test
    fun whatCannotBeReadIsTheDefault() {
        for (saved in listOf("not json", "[]", """{"no.such.command":"f2"}""", """{"pane.next":"mod+hyper"}""", """{"pane.next":7}""", """{"pane.next":null}""", """{"pane.next":["f2"]}""", """{"pane.next":"mod+c"}""", """{"pane.next":"mod+t"}""")) {
            val keys = bindings(MemoryPrefs().apply { set("keys", saved) })
            assertFalse(keys.anyChanged, saved)
            assertEquals(command("pane.next").default, keys.chord(command("pane.next")), saved)
        }
        val keys = bindings(MemoryPrefs().apply { set("keys", """{"no.such.command":"f2","pane.next":"f3"}""") })
        assertEquals(chord("f3"), keys.chord(command("pane.next")), "an unknown id took the rest with it")
    }

    @Test
    fun aKeyInUseNamesWhatHasItAndIsTakenOnlyWhenAsked() {
        val keys = bindings()
        val find = assertNotNull(command("pane.find").default)
        assertEquals(Binding.Taken(command("pane.find")), keys.bind(command("pane.next"), find))
        assertEquals(command("pane.find"), keys.commandFor(find))
        assertEquals(Binding.Done, keys.bind(command("pane.next"), find, take = true))
        assertEquals(command("pane.next"), keys.commandFor(find))
        assertNull(keys.chord(command("pane.find")))

        val clashing = bindings(MemoryPrefs().apply { set("keys", """{"pane.next":"${find.encode()}"}""") })
        assertEquals(listOf(command("pane.find")), clashing.conflicts(command("pane.next")))
        assertEquals(listOf(command("pane.next")), clashing.conflicts(command("pane.find")))
        assertEquals(command("pane.next"), clashing.commandFor(find), "the key somebody chose is the one that runs")
    }
}
