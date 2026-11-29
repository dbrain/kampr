package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.theme.BrutalistFamily
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.PhosphorFamily
import dev.kampr.shared.theme.SoftFamily
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.WarmFamily
import dev.kampr.shared.theme.on
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue

private const val ASKED =
    "which keys does the grammar accept, and does it take the ones the review strip already draws?"
private const val SHORT = "Go on."
private const val ANSWERED =
    "Six, and they are documented in the probe log beside the measurement that established each one."

private fun bothSpeakers(): KamprStore {
    val store = KamprStore()
    store.accept(
        ServerMsg.Convo(
            pane = PANE_ID,
            cursor = "u-1",
            more = false,
            turns = listOf(
                proseTurn("u-1", ASKED, role = "user"),
                proseTurn("a-2", ANSWERED),
                proseTurn("u-3", SHORT, role = "user"),
            ),
        ),
    )
    return store
}

@Composable
private fun Transcript(store: KamprStore, size: DpSize = DpSize(PORTRAIT.first, PORTRAIT.second)) {
    CompositionLocalProvider(
        LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
        LocalPaneIo provides RecordingIo,
    ) {
        Box(Modifier.size(size)) {
            ConversationView(store.pane(PANE_ID), demoInfo(), Modifier.fillMaxSize())
        }
    }
}

@OptIn(ExperimentalTestApi::class)
class TurnFrameSurfaceTest {
    // Both speakers start at the column's left edge: who spoke is the box a person's words are in.
    @Test
    fun anAskIsABoxAtTheLeftAndAReplyIsTheColumn() = runComposeUiTest {
        setContent { Transcript(bothSpeakers()) }
        waitForIdle()
        val ask = onNodeWithText(ASKED, substring = true).fetchSemanticsNode().boundsInRoot
        val short = onNodeWithText(SHORT, substring = true).fetchSemanticsNode().boundsInRoot
        val head = onNodeWithContentDescription("Put away the reply of", substring = true)
            .fetchSemanticsNode().boundsInRoot
        val copy = onNodeWithContentDescription("Copy the last message of the reply of", substring = true)
            .fetchSemanticsNode().boundsInRoot
        val step = onNodeWithText(ANSWERED, substring = true).fetchSemanticsNode().boundsInRoot
        assertEquals(head.left + 14f, ask.left, "an ask's box does not start where a reply does")
        assertEquals(ask.left, short.left, "a short ask does not start where a long one does")
        assertEquals(head.left, step.left, "a step is indented out of the box its head draws")
        assertEquals(head.right + 12f, copy.left, "the copy glyph, rather than its target, does not end the column")
    }

    // A message takes the width its words need, up to the whole column, so one the page has room
    // for on a line is on a line.
    @Test
    fun anAskTakesTheWidthItsWordsNeed() = runComposeUiTest {
        setContent { Transcript(bothSpeakers(), DpSize(1800.dp, 900.dp)) }
        waitForIdle()
        val ask = onNodeWithText(ASKED, substring = true).fetchSemanticsNode().boundsInRoot
        val short = onNodeWithText(SHORT, substring = true).fetchSemanticsNode().boundsInRoot
        assertEquals(short.height, ask.height, "an ask wrapped with room beside it: ${ask.width} wide")
    }

    // The trap this walked into twice: `accent` and `working` are the *same colour* in Phosphor and
    // in Warm, and `done` is `text` in Brutalist, so a scheme built on two status hues reads as one
    // in half the themes shipped. Every theme, both grounds, or the frame says nothing.
    @Test
    fun theTwoSpeakersWearDifferentColoursInEveryThemeOnBothGrounds() {
        for (family in listOf(SoftFamily, PhosphorFamily, WarmFamily, BrutalistFamily)) {
            for (ground in Ground.entries) {
                val tokens = tokensFor(family.on(ground), TypeScale.Phone, ground)
                val you = speakerSkin(tokens, Speaker.You, "claude")
                val agent = speakerSkin(tokens, Speaker.Agent, "claude")
                val where = "${family.id.key} on $ground"
                assertNotEquals(you.tone, agent.tone, "one colour for both speakers in $where")
                assertNotEquals(you.label, agent.label, "one label for both speakers in $where")
                assertTrue(you.bubble && !agent.bubble, "both speakers are boxed alike in $where")
                assertTrue(you.tone.alpha > 0f && agent.tone.alpha > 0f, "an invisible label in $where")
            }
        }
    }
}
