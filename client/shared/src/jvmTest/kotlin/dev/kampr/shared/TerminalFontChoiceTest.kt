package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontListFontFamily
import androidx.compose.ui.text.platform.LoadedFont
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprTheme
import dev.kampr.shared.theme.LocalTerminalFont
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.TerminalFont
import dev.kampr.shared.theme.ThemeMode
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.rememberHeld
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AppearanceScreen
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

internal fun <T> device(prefs: Prefs, block: AppState.() -> T): T {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    return try {
        AppState(scope, KamprStore(), prefs, null).block()
    } finally {
        scope.cancel()
    }
}

internal fun FontFamily?.faces(): List<String> = (this as FontListFontFamily).fonts.map { (it as LoadedFont).identity }

@OptIn(ExperimentalTestApi::class)
class TerminalFontChoiceTest {
    @Test
    fun thePickOutlivesTheSessionThatMadeIt() {
        val prefs = MemoryPrefs()
        device(prefs) {
            assertEquals(TerminalFont.JetBrainsMono, terminalFont)
            selectTerminalFont(TerminalFont.Hack)
        }
        assertEquals(TerminalFont.Hack, device(prefs) { terminalFont })
    }

    @Test
    fun aFontThisBuildDoesNotCarryIsTheDefaultOne() {
        val prefs = MemoryPrefs().apply { set("terminal.font", "comic") }
        assertEquals(TerminalFont.JetBrainsMono, device(prefs) { terminalFont })
    }

    @Test
    fun theSettingShowsWhatIsPickedAndASampleOfIt() = runComposeUiTest {
        val picked = mutableListOf<TerminalFont>()
        val tokens = phoneTokens()
        setContent {
            CompositionLocalProvider(LocalTokens provides tokens, LocalTerminalFont provides TerminalFont.Hack) {
                Box(Modifier.size(411.dp, 1400.dp)) {
                    AppearanceScreen(themeOf("soft").id, ThemeMode.Dark, {}, {}, { picked += it }, {}, {})
                }
            }
        }
        for (font in TerminalFont.entries) {
            val node = onNodeWithContentDescription("${font.title} terminal font")
            assertEquals(font == TerminalFont.Hack, node.fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected))
            node.performClick()
        }
        assertEquals(TerminalFont.entries.toList(), picked)
        onNodeWithContentDescription("A sample of the terminal in Hack").assertIsDisplayed()
        val laid = mutableListOf<TextLayoutResult>()
        assertTrue(
            onNodeWithText("cargo test", substring = true, useUnmergedTree = true)
                .fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!.invoke(laid),
        )
        assertEquals(tokens.fonts.terminal, laid.single().layoutInput.style.fontFamily)
    }

    @Test
    fun onlyThePickedFacesAreLoadedAndAChangeSwapsThem() = runComposeUiTest {
        var font by mutableStateOf(TerminalFont.JetBrainsMono)
        var drawn: FontFamily? = null
        setContent {
            KamprTheme(themeOf("soft"), TypeScale.Desk, Ground.Dark, font) {
                drawn = Kampr.tokens.fonts.terminal
            }
        }
        waitUntil(timeoutMillis = 10_000) { drawn != null }
        assertEquals(STYLES.map { "kmono-$it" }, drawn.faces())
        font = TerminalFont.Hack
        waitUntil(timeoutMillis = 10_000) { drawn.faces().first() != "kmono-regular" }
        assertEquals(STYLES.map { "khack-$it" }, drawn.faces())
    }

    @Test
    fun theFaceBeingDrawnIsKeptUntilThePickedOneArrivesEvenAfterAFailure() = runComposeUiTest {
        var key by mutableStateOf("old")
        var tries = 0
        val seen = mutableListOf<String?>()
        setContent {
            val wanted = key
            seen += rememberHeld(wanted) {
                if (wanted == "new" && ++tries == 1) {
                    delay(500)
                    error("the node is away")
                }
                wanted
            }
        }
        waitUntil { seen.last() == "old" }
        key = "new"
        waitUntil(timeoutMillis = 10_000) { seen.last() == "new" }
        assertEquals(2, tries)
        assertEquals(listOf(null, "old", "new"), seen.distinct())
        assertTrue(seen.drop(seen.indexOf("old")).none { it == null }, "the app was taken down to load a font: $seen")
    }

    @Test
    fun aThemePreviewInsideTheAppInheritsThePick() = runComposeUiTest {
        var drawn: FontFamily? = null
        setContent {
            KamprTheme(themeOf("soft"), TypeScale.Desk, Ground.Dark, TerminalFont.Hack) {
                KamprTheme(themeOf("phosphor"), TypeScale.Desk) { drawn = Kampr.tokens.fonts.terminal }
            }
        }
        waitUntil(timeoutMillis = 10_000) { drawn != null }
        assertEquals("khack-regular", drawn.faces().first())
    }
}
