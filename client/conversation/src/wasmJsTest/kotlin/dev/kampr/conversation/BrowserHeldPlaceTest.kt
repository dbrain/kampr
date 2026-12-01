package dev.kampr.conversation

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.text.BasicText
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.v2.runComposeUiTest
import kotlin.test.Test
import kotlin.test.assertEquals

// The browser has no system face to fall back on (#416), and a place no face can draw is a box.
@OptIn(ExperimentalTestApi::class)
class BrowserHeldPlaceTest {
    @Test
    fun aTilesPlaceInTheLineTakesNoRoom() = runComposeUiTest {
        setContent {
            Column {
                BasicText("does match", Modifier.testTag("plain"))
                BasicText("does ${HELD_PLACE}match", Modifier.testTag("held"))
            }
        }
        waitForIdle()
        fun width(tag: String) = onNodeWithTag(tag).fetchSemanticsNode().size.width
        assertEquals(width("plain"), width("held"))
    }
}
