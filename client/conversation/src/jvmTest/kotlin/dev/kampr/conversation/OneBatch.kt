package dev.kampr.conversation

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.text.AnnotatedString
import kotlin.test.assertTrue

// One batch of input: nothing recomposes between the words and the press that acts on them.
@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.typeAndPress(field: String, words: String, press: String = field) {
    fun actions(name: String) = onAllNodesWithContentDescription(name).fetchSemanticsNodes().first().config
    val type = checkNotNull(actions(field)[SemanticsActions.InsertTextAtCursor].action)
    val act = checkNotNull(actions(press).let { if (press == field) it[SemanticsActions.OnImeAction] else it[SemanticsActions.OnClick] }.action)
    runOnIdle {
        assertTrue(type(AnnotatedString(words)))
        act()
    }
    waitForIdle()
}

// The same batch with the return pressed as a key, which a preview handler takes before the field.
@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.typeAndReturn(field: String, words: String) {
    val node = onNodeWithContentDescription(field)
    val type = checkNotNull(node.fetchSemanticsNode().config[SemanticsActions.InsertTextAtCursor].action)
    mainClock.autoAdvance = false
    runOnUiThread { type(AnnotatedString(words)) }
    node.performKeyInput { pressKey(Key.Enter) }
    mainClock.autoAdvance = true
    waitForIdle()
}
