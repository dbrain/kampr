package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.unit.dp
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import kotlin.test.Test
import kotlin.test.assertEquals

private const val REPLY = "Reply to claude"

@OptIn(ExperimentalTestApi::class)
class ComposerMarkdownTest {
    private var held = ""
    private val sent = mutableListOf<String>()

    private fun box(block: ComposeUiTest.() -> Unit) = runComposeUiTest {
        setContent {
            CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Desk), LocalHardKeyboard provides true) {
                Box(Modifier.size(600.dp, 300.dp)) {
                    Composer("claude", enabled = true, onSend = { sent += it }, onDraft = { held = it })
                }
            }
        }
        waitForIdle()
        block()
    }

    private fun ComposeUiTest.type(text: String) {
        for (ch in text) onNodeWithContentDescription(REPLY).performTextInput(ch.toString())
        waitForIdle()
    }

    private fun ComposeUiTest.press(key: Key, shift: Boolean = false) {
        onNodeWithContentDescription(REPLY).performKeyInput { if (shift) withKeyDown(Key.ShiftLeft) { pressKey(key) } else pressKey(key) }
        waitForIdle()
    }

    private fun ComposeUiTest.shown() = onNodeWithContentDescription(REPLY).fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    @Test
    fun anAngleAndASpaceIsAQuoteUntilABackspaceAtItsFront() = box {
        type(">")
        assertEquals(">", shown())
        type(" ")
        assertEquals(" " to "> ", shown() to held)
        type("hi")
        assertEquals("hi" to "> hi", shown() to held)
        repeat(2) { press(Key.Backspace) }
        assertEquals(" " to "> ", shown() to held)
        press(Key.Backspace)
        assertEquals("" to "", shown() to held)
    }

    @Test
    fun backspaceAtTheFrontOfAQuoteWithWordsLeavesTheWords() = box {
        type("> hi")
        press(Key.MoveHome)
        press(Key.Backspace)
        assertEquals("hi" to "hi", shown() to held)
    }

    @Test
    fun wordsTypedAtTheFrontOfAQuoteAreInIt() = box {
        type("> there")
        press(Key.MoveHome)
        type("hi ")
        assertEquals("hi there" to "> hi there", shown() to held)
    }

    @Test
    fun aNewLineCarriesTheQuoteOnAndOneInAnEmptyLineEndsIt() = box {
        type("> one")
        press(Key.Enter, shift = true)
        type("two")
        assertEquals("one\ntwo" to "> one\n> two", shown() to held)
        press(Key.Enter, shift = true)
        press(Key.Enter, shift = true)
        type("mine")
        assertEquals("one\ntwo\nmine" to "> one\n> two\nmine", shown() to held)
        press(Key.Enter)
        assertEquals(listOf("> one\n> two\nmine"), sent, "the words sent are the markdown and not what was shown for it")
    }

    @Test
    fun aNewLineCarriesAListOnAndOneInAnEmptyItemEndsIt() = box {
        type("1. one")
        press(Key.Enter, shift = true)
        type("two\n")
        assertEquals("1. one\n2. two\n3. ", held, "the soft keyboard's own return and the chord are one thing")
        press(Key.Enter, shift = true)
        type("- a\nb")
        assertEquals("1. one\n2. two\n- a\n- b", held)
        repeat(2) { press(Key.Backspace) }
        assertEquals("1. one\n2. two\n- a\n", held)
    }

    @Test
    fun everythingElseIsColouredAndNotTakenOut() = box {
        type("**bold** and `code`")
        assertEquals("**bold** and `code`" to "**bold** and `code`", shown() to held)
    }
}
