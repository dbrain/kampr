package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import dev.kampr.shared.ui.KField
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val FIELD = "the field"

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.show(field: @Composable () -> Unit) {
    setContent { Bars { Box(Modifier.size(420.dp, 200.dp)) { field() } } }
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.shown(): String = onNodeWithContentDescription(FIELD).fetchSemanticsNode().config[SemanticsProperties.EditableText].text

@OptIn(ExperimentalTestApi::class)
class KFieldTest {
    @Test
    fun an_edit_the_caller_declines_is_taken_back_off_the_screen() = runComposeUiTest {
        show { KField(FIELD, "as it was", onText = {}) }
        onNodeWithContentDescription(FIELD).performTextInput("!")
        waitForIdle()
        assertEquals("as it was", shown())
    }

    @Test
    fun an_edit_the_caller_rewrites_is_shown_as_the_caller_has_it() = runComposeUiTest {
        var text by mutableStateOf("")
        show { KField(FIELD, text, onText = { text = it.uppercase() }) }
        for (ch in "path") {
            onNodeWithContentDescription(FIELD).performTextInput(ch.toString())
            waitForIdle()
        }
        assertEquals("PATH", text)
        assertEquals("PATH", shown())
    }

    // A declined edit is taken back a frame or two later, and what is typed until then is newer than
    // what was declined: the caller took it.
    @Test
    fun a_key_typed_while_an_edit_is_being_taken_back_is_kept() {
        for (frames in 0..4) {
            runComposeUiTest {
                var text by mutableStateOf("ab")
                var left = -1
                var typed = false
                var ticking by mutableStateOf(true)
                lateinit var type: (String) -> Unit
                mainClock.autoAdvance = false
                setContent {
                    // Ahead of the field in every frame, so the key lands after the frame the field
                    // waits for and before it acts on it.
                    LaunchedEffect(ticking) {
                        while (ticking) {
                            withFrameNanos { }
                            if (left-- == 0) {
                                type("c")
                                typed = true
                            }
                        }
                    }
                    Bars { Box(Modifier.size(420.dp, 200.dp)) { KField(FIELD, text, onText = { if (!it.endsWith("!")) text = it }) } }
                }
                mainClock.advanceTimeBy(100)
                val insert = onNodeWithContentDescription(FIELD).fetchSemanticsNode().config[SemanticsActions.InsertTextAtCursor].action!!
                type = { assertTrue(insert(AnnotatedString(it))) }
                runOnUiThread {
                    type("!")
                    left = frames
                }
                repeat(12) {
                    mainClock.advanceTimeByFrame()
                    if (typed) assertTrue(shown().endsWith("c"), "after $frames frames the key was taken off the screen: ${shown()}")
                }
                ticking = false
                mainClock.autoAdvance = true
                waitForIdle()
                assertTrue(text.endsWith("c"), "a key typed after $frames frames was lost: $text")
                assertEquals(text, shown())
            }
        }
    }

    // The keyboard's action key can follow a character in the same batch of input, before the
    // caller has been told of it.
    @Test
    fun submitting_tells_the_caller_what_was_typed_first() = runComposeUiTest {
        var text by mutableStateOf("")
        var sent: String? = null
        show { KField(FIELD, text, onSubmit = { sent = text }, onText = { text = it }) }
        onNodeWithContentDescription(FIELD).performTextInput("y")
        val actions = onNodeWithContentDescription(FIELD).fetchSemanticsNode().config
        runOnIdle {
            assertTrue(actions[SemanticsActions.InsertTextAtCursor].action!!(AnnotatedString("es")))
            actions[SemanticsActions.OnImeAction].action!!()
        }
        assertEquals("yes", sent)
    }
}
