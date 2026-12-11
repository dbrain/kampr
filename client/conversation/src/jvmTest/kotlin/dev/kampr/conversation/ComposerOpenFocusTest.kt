package dev.kampr.conversation

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.SafeArea
import kotlin.test.Test
import kotlin.test.assertEquals

// The report of 2026-12-11: a Claude opened on the conversation pane, and the first keys typed went
// nowhere, where a terminal pane takes them at once. A phone is left alone: focus there raises the
// soft keyboard over the transcript somebody opened to read.
@OptIn(ExperimentalTestApi::class)
class ComposerOpenFocusTest {
    @Test
    fun theReplyBoxHasTheKeysAsSoonAsItOpensOnlyWhereAKeyboardIsThereToTypeAndItMayWrite() {
        for ((keyboard, enabled, focused) in listOf(
            Triple(true, true, true),
            Triple(false, true, false),
            Triple(true, false, false),
        )) {
            runComposeUiTest {
                setContent {
                    CompositionLocalProvider(
                        LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
                        LocalSafeArea provides SafeArea(top = 0.dp, bottom = 0.dp),
                        LocalHardKeyboard provides keyboard,
                    ) {
                        Composer("claude", enabled = enabled, onSend = {})
                    }
                }
                waitForIdle()
                val box = onNodeWithContentDescription(if (enabled) "Reply to claude" else "Read-only device — replies are refused")
                val has = box.fetchSemanticsNode().config.getOrElse(SemanticsProperties.Focused) { false }
                assertEquals(focused, has, "keyboard=$keyboard enabled=$enabled")
            }
        }
    }
}
