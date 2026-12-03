package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.AS_TYPED
import dev.kampr.shared.theme.CodeFont
import dev.kampr.shared.theme.FamilyId
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTheme
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalCodeFont
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.TerminalFont
import dev.kampr.shared.theme.ThemeMode
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.code
import dev.kampr.shared.theme.gapsOfForTest
import dev.kampr.shared.theme.rememberHeld
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.theme.typed
import dev.kampr.shared.theme.withGlyphFallback
import dev.kampr.shared.ui.AppearanceScreen
import kotlinx.coroutines.delay
import org.jetbrains.skia.Bitmap
import org.jetbrains.skia.ImageInfo
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertSame
import kotlin.test.assertTrue

private fun KamprTokens.with(fonts: KamprFonts) = KamprTokens(spec, fonts, type)

private val JETBRAINS = listOf("jbm-400", "jbm-500", "jbm-700")
private val PLEX = listOf("plex-400", "plex-500", "plex-600")

private fun pixels(content: @Composable () -> Unit): ByteArray = onSceneThread {
    val scene = ImageComposeScene(width = 300, height = 120, density = Density(1f)) { content() }
    val image = scene.render()
    val bitmap = Bitmap().also { it.allocPixels(ImageInfo.makeN32Premul(image.width, image.height)) }
    check(image.readPixels(bitmap)) { "the scene rendered no pixels" }
    scene.close()
    bitmap.readPixels()!!
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.laid(text: String): TextLayoutResult {
    val laid = mutableListOf<TextLayoutResult>()
    assertTrue(
        onNodeWithText(text, substring = true, useUnmergedTree = true)
            .fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!.invoke(laid),
    )
    return laid.single()
}

@OptIn(ExperimentalTestApi::class)
class CodeFontChoiceTest {
    @Test
    fun thePickOutlivesTheSessionThatMadeIt() {
        val prefs = MemoryPrefs()
        for (font in CodeFont.entries) {
            device(prefs) { selectCodeFont(font) }
            assertEquals(font, device(prefs) { codeFont })
        }
    }

    @Test
    fun withNothingPickedOrAFontThisBuildDoesNotCarryItIsTheThemes() {
        assertEquals(CodeFont.Theme, device(MemoryPrefs()) { codeFont })
        val prefs = MemoryPrefs().apply { set("code.font", "comic") }
        assertEquals(CodeFont.Theme, device(prefs) { codeFont })
    }

    @Test
    fun theSettingNamesTheThemesFaceAndShowsASampleOfThePick() = runComposeUiTest {
        val picked = mutableListOf<CodeFont>()
        val tokens = tokensFor(themeOf("soft"), TypeScale.Phone, Ground.Dark)
        val chosen = tokens.fonts.copy(code = family(FamilyId.JetBrainsMono))
        setContent {
            CompositionLocalProvider(LocalTokens provides tokens.with(chosen), LocalCodeFont provides CodeFont.JetBrainsMono) {
                Box(Modifier.size(411.dp, 1400.dp)) {
                    AppearanceScreen(themeOf("soft").id, ThemeMode.Dark, {}, {}, {}, { picked += it }, {})
                }
            }
        }
        val titles = listOf("Theme (IBM Plex Mono)", "JetBrains Mono", "IBM Plex Mono")
        for ((font, title) in CodeFont.entries.zip(titles)) {
            val node = onNodeWithContentDescription("$title code font")
            assertEquals(font == CodeFont.JetBrainsMono, node.fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected))
            node.performClick()
        }
        assertEquals(CodeFont.entries.toList(), picked)
        assertFalse(laid(titles.first()).isLineEllipsized(0), "the theme's face is not named in full")
        assertEquals(chosen.code, laid("fn pick").layoutInput.style.fontFamily)
        onNodeWithContentDescription("A sample of the code in JetBrains Mono").fetchSemanticsNode()
    }

    @Test
    fun theThemesOwnFaceIsTheCodesUntilOneIsPickedAndOnlyThePickedFacesAreLoaded() = runComposeUiTest {
        var font by mutableStateOf(CodeFont.Theme)
        var theme by mutableStateOf("soft")
        var drawn: KamprFonts? = null
        setContent {
            KamprTheme(themeOf(theme), TypeScale.Desk, Ground.Dark, TerminalFont.JetBrainsMono, font) {
                drawn = Kampr.tokens.fonts
            }
        }
        fun settled(faces: List<String>) = waitUntil(timeoutMillis = 10_000) { drawn?.code?.faces() == faces }
        settled(PLEX)
        assertSame(drawn!!.mono, drawn.code, "the default loaded faces of its own")
        val body = drawn.ui
        font = CodeFont.JetBrainsMono
        settled(JETBRAINS)
        assertEquals(PLEX, drawn.mono.faces(), "the theme's labels changed face with the code")
        assertEquals(body, drawn.ui)
        assertTrue(drawn.codeGaps.holds(0x20B4), "the gaps are not the picked face's")
        assertFalse(drawn.monoGaps.holds(0x20B4))
        theme = "phosphor"
        waitUntil(timeoutMillis = 10_000) { drawn.mono.faces() == JETBRAINS }
        font = CodeFont.IbmPlexMono
        settled(PLEX)
        assertFalse(drawn.codeGaps.holds(0x20B4))
        font = CodeFont.Theme
        settled(JETBRAINS)
        assertSame(drawn.mono, drawn.code)
    }

    @Test
    fun aThemePreviewInsideTheAppInheritsThePick() = runComposeUiTest {
        var drawn: KamprFonts? = null
        setContent {
            KamprTheme(themeOf("soft"), TypeScale.Desk, Ground.Dark, TerminalFont.JetBrainsMono, CodeFont.IbmPlexMono) {
                KamprTheme(themeOf("phosphor"), TypeScale.Desk) { drawn = Kampr.tokens.fonts }
            }
        }
        waitUntil(timeoutMillis = 10_000) { drawn?.code?.faces() == PLEX }
    }

    @Test
    fun theThemesFaceStandsInFromTheFirstFrameAndThroughAFailure() = runComposeUiTest {
        var tries = 0
        val seen = mutableListOf<String?>()
        setContent {
            seen += rememberHeld("picked", standIn = "theme") {
                if (++tries == 1) {
                    delay(500)
                    error("the node is away")
                }
                "picked"
            }
        }
        waitUntil(timeoutMillis = 10_000) { seen.last() == "picked" }
        assertEquals(2, tries)
        assertEquals(listOf<String?>("theme", "picked"), seen.distinct())
    }

    @Test
    fun anUntouchedSetOfFontsDrawsCodeInTheMonoFace() {
        val fonts = KamprFonts(FontFamily.Default, FontFamily.Monospace, FontFamily.Serif, gapsOfForTest(FamilyId.Manrope), gapsOfForTest(FamilyId.IbmPlexMono))
        assertEquals(fonts.mono, fonts.code)
        assertSame(fonts.monoGaps, fonts.codeGaps)
    }

    @Test
    fun everyFaceIsAnsweredForByItsOwnGaps() {
        val fonts = KamprFonts(
            FontFamily.Default,
            FontFamily.Monospace,
            FontFamily.Serif,
            gapsOfForTest(FamilyId.Manrope),
            gapsOfForTest(FamilyId.IbmPlexMono),
            FontFamily.Cursive,
            gapsOfForTest(FamilyId.JetBrainsMono),
        )
        assertSame(fonts.uiGaps, fonts.gapsIn(fonts.ui))
        assertSame(fonts.uiGaps, fonts.gapsIn(null))
        assertSame(fonts.monoGaps, fonts.gapsIn(fonts.mono))
        assertSame(fonts.codeGaps, fonts.gapsIn(fonts.code))
        assertFalse(fonts.gapsIn(fonts.terminal).holds(0x2705))
    }

    // `∅` is in Manrope and in neither code face; `├` is the other way about.
    @Test
    fun inlineCodeIsAnsweredForByTheCodeFaceRatherThanTheSentencesOwn() {
        val ui = gapsOfForTest(FamilyId.Manrope)
        val code = gapsOfForTest(FamilyId.JetBrainsMono)
        assertTrue(!ui.holds(0x2205) && code.holds(0x2205) && ui.holds(0x251C) && !code.holds(0x251C))
        val source = buildAnnotatedString {
            append("∅ ├ ")
            withStyle(SpanStyle(fontFamily = FontFamily.Monospace)) { append("∅ ├") }
        }
        val routed = source.withGlyphFallback(ui, FontFamily.Serif) { if (it == FontFamily.Monospace) code else ui }
        val aimed = routed.spanStyles.filter { it.item.fontFamily == FontFamily.Serif }.map { it.start to it.end }
        assertEquals(listOf(2 to 3, 4 to 5), aimed)
    }

    @Test
    fun codeJoinsItsLigaturesAndADiffShowsTheCharactersThatWereTyped() {
        val face = family(FamilyId.JetBrainsMono)
        val tokens = tokensFor(themeOf("soft"), TypeScale.Desk, Ground.Dark).let { it.with(it.fonts.copy(code = face)) }
        val code = tokens.code(TextStyle(fontSize = 40.sp))
        val diff = tokens.typed(TextStyle(fontSize = 40.sp))
        val span = SpanStyle(fontFamily = face, fontFeatureSettings = AS_TYPED)
        for (typed in listOf("=>", "!=", "->", "===", "<=", ">=")) {
            val apart = pixels { Row { for (c in typed) BasicText(c.toString(), style = code) } }
            val joined = pixels { BasicText(typed, style = code) }
            assertFalse(joined.contentEquals(apart), "$typed is drawn apart in code")
            assertContentEquals(apart, pixels { BasicText(typed, style = diff) }, "$typed is drawn as one glyph in a diff")
            val inline = buildAnnotatedString { withStyle(span) { append(typed) } }
            assertContentEquals(apart, pixels { BasicText(inline, style = code) }, "inline $typed is drawn as one glyph in a diff")
        }
    }
}
