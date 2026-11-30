package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ContextUse
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.Running
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val LAUNCHED = "2026-08-27T09:04:00.000Z"

// 09:06:11 against a launch at 09:04:00 — two minutes and eleven seconds.
private const val NOW = 1787821571000.0

// The end of an answer that is longer than the screen, which is the only shape that can be sat
// on: a transcript short enough to fit leaves its last line nowhere near the foot, and a strip
// covering nothing proves nothing.
private const val LAST_LINE = "That paragraph is the end of the newest thing the agent said."

private fun tallAnswer(): String = (1..40).joinToString("\n\n") { "Paragraph $it of an answer that runs well past one screen." } +
    "\n\n" + LAST_LINE

private fun running(vararg entries: Running, tall: Boolean = false): PaneState = paneWithStore(*entries, tall = tall).second

private fun paneWithStore(vararg entries: Running, tall: Boolean = false): Pair<KamprStore, PaneState> {
    val store = KamprStore()
    store.accept(
        ServerMsg.Convo(
            pane = PANE_ID,
            cursor = "c-1",
            more = false,
            turns = listOfNotNull(
                Turn("c-1", "user", null, listOf(Block.Md("start the build"))),
                if (tall) Turn("a-1", "assistant", null, listOf(Block.Md(tallAnswer()))) else null,
            ),
        ),
    )
    store.accept(ServerMsg.ConvoFacets(PANE_ID, Facets(running = entries.toList())))
    return store to store.pane(PANE_ID)
}

private val TWO = arrayOf(
    Running("t1", "agent", "Agent", "close the width gaps", LAUNCHED),
    Running("t2", "shell", "Bash", "the workspace build", LAUNCHED),
)

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.screen(pane: PaneState) {
    setContent {
        CompositionLocalProvider(
            LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
            LocalPaneIo provides RecordingIo,
        ) {
            Box(Modifier.size(PORTRAIT.first, PORTRAIT.second)) {
                ConversationView(pane, demoInfo(), Modifier.fillMaxSize(), clock = { NOW })
            }
        }
    }
    waitForIdle()
}

private const val OPEN = "Show the activity"
private const val SHUT = "Hide the activity"
private val FULL = ServerMsg.ConvoContext(PANE_ID, ContextUse(105_000, 125_000))
private val DRAWN = ServerMsg.ConvoAbilities(PANE_ID, Abilities(facts = listOf("context")))

// The operator, on 0.1.49: *"i was expecting some representation in a static location ... because
// sometimes claude leaves shells open forever and 'working' can mean nothing but 'a shell was left
// running'"*.
@OptIn(ExperimentalTestApi::class)
class ActivityLineTest {
    private fun ComposeUiTest.spoken(): String = onNodeWithContentDescription(" running", substring = true)
        .fetchSemanticsNode().config[SemanticsProperties.ContentDescription].first()

    // Opened, every launch is named with a stopwatch of its own — which is what the operator
    // opens it for, and what the count alone cannot say.
    @Test
    fun anOpenStripNamesEveryLaunchWithAStopwatchOfItsOwn() = runComposeUiTest {
        screen(running(*TWO))
        onNodeWithContentDescription(OPEN).performClick()
        waitForIdle()
        onNodeWithText("close the width gaps", useUnmergedTree = true).assertIsDisplayed()
        onNodeWithText("the workspace build", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(2, onAllNodesWithText("2m 11s", useUnmergedTree = true).fetchSemanticsNodes().size)
    }

    // Two launches is two rows over the transcript and eight is a wall of them, so the strip opens
    // shut and the count — the one thing it exists to say — is what stands there. The rows are one
    // press away and nothing about the press reaches the pane.
    @Test
    fun theStripOpensFoldedToItsCountAndTheRowsAreOnePressAway() = runComposeUiTest {
        screen(running(*TWO))
        RecordingIo.sent.clear()
        assertTrue(
            onAllNodesWithText("close the width gaps", substring = true, useUnmergedTree = true)
                .fetchSemanticsNodes().isEmpty(),
            "the strip drew every row before anybody asked it to",
        )
        onNodeWithText("2 running", ignoreCase = true, useUnmergedTree = true).assertIsDisplayed()

        onNodeWithContentDescription(OPEN).performClick()
        waitForIdle()
        onNodeWithText("the workspace build", useUnmergedTree = true).assertIsDisplayed()
        onNodeWithText("2 running", ignoreCase = true, useUnmergedTree = true).assertIsDisplayed()

        onNodeWithContentDescription(SHUT).performClick()
        waitForIdle()
        assertTrue(
            onAllNodesWithText("close the width gaps", substring = true, useUnmergedTree = true)
                .fetchSemanticsNodes().isEmpty(),
            "the rows stayed up after the strip was folded again",
        )
        assertEquals(emptyList(), RecordingIo.sent, "folding the strip wrote to the pane")
    }

    // A fold takes the names off the screen and it must not take them off the accessibility line
    // with them: a reader with no eyes on a folded strip is told at least what a reader with eyes
    // on it can see, which is the count, and here rather more.
    @Test
    fun aFoldedStripStillNamesWhatIsRunning() = runComposeUiTest {
        screen(running(*TWO))
        val label = spoken()
        assertTrue(label.startsWith("2 running, folded: "), label)
        assertTrue(label.contains("close the width gaps, agent"), label)
        assertTrue(label.contains("the workspace build, shell"), label)
    }

    @Test
    fun aSingleLaunchNamesItselfAndItsStopwatchUnopened() = runComposeUiTest {
        screen(running(Running("t2", "shell", "Bash", "the workspace build", LAUNCHED)))
        onNodeWithText("· the workspace build", useUnmergedTree = true).assertIsDisplayed()
        onNodeWithText("2m 11s", useUnmergedTree = true).assertIsDisplayed()
    }

    // `kind` is an open string: a word this release has never heard of is the harness's own.
    @Test
    fun aKindThisReleaseHasNeverHeardOfIsPrinted() = runComposeUiTest {
        screen(running(Running("t3", "sandbox", title = "pack the image")))
        onNodeWithContentDescription(OPEN).performClick()
        waitForIdle()
        onNodeWithText("sandbox · pack the image", useUnmergedTree = true).assertIsDisplayed()
    }

    // The two are unrelated facts: apart on the line, and under headings of their own when opened.
    @Test
    fun theContextStandsApartFromWhatIsRunning() = runComposeUiTest {
        val (store, pane) = paneWithStore(*TWO)
        store.accept(DRAWN)
        store.accept(FULL)
        screen(pane)
        val count = onNodeWithText("2 running", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val context = onNodeWithText("84%", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(count.right < PORTRAIT.first / 2 && context.left > PORTRAIT.first / 2, "${count.right} and ${context.left}")
        onNodeWithContentDescription(OPEN).performClick()
        waitForIdle()
        for (heading in listOf("2 running", "Context")) {
            assertTrue(onAllNodesWithText(heading, ignoreCase = true, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty(), heading)
        }
        onNodeWithText("105k of 125k tokens · 84%", useUnmergedTree = true).assertExists()
    }

    // On a phone the ring stands for the word, which a screen reader is still told.
    @Test
    fun thePhoneSaysTheContextAsARingAndAWideWindowInWords() {
        for ((size, words) in listOf(PORTRAIT to 0, LANDSCAPE to 1)) {
            runComposeUiTest {
                val (store, pane) = paneWithStore(*TWO)
                store.accept(DRAWN)
                store.accept(FULL)
                seamView(size, pane)
                assertEquals(words, onAllNodesWithText("Context", useUnmergedTree = true).fetchSemanticsNodes().size, "$size")
                onNodeWithText("84%", useUnmergedTree = true).assertIsDisplayed()
                assertTrue(onAllNodesWithContentDescription("Context, 105k of 125k tokens", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty())
            }
        }
    }

    @Test
    fun withNothingRunningTheContextIsTheWholeOfTheLine() = runComposeUiTest {
        val (store, pane) = paneWithStore()
        store.accept(DRAWN)
        store.accept(FULL)
        screen(pane)
        onNodeWithText("84%", useUnmergedTree = true).assertIsDisplayed()
        assertTrue(onAllNodesWithText("running", substring = true, useUnmergedTree = true).fetchSemanticsNodes().isEmpty())
    }

    // Open in a phone with its keys up, the line would be the reply box's room.
    @Test
    fun aPaneTooShortForTheLineKeepsTheReplyBox() = runComposeUiTest {
        seamView(LANDSCAPE.first to 180.dp, running(*TWO))
        assertEquals(0, onAllNodesWithContentDescription(OPEN).fetchSemanticsNodes().size)
        onNodeWithContentDescription("Reply to", substring = true).assertIsDisplayed()
    }

    // A terminal's Claude says it twice, in its hooks and in its transcript, and only its hooks say
    // when a shell's output can be followed.
    @Test
    fun aLaunchBothSourcesNameIsListedOnceAndOpensWhereThereIsSomethingToOpen() {
        val store = KamprStore()
        store.accept(
            ServerMsg.ConvoFacets(
                PANE_ID,
                Facets(
                    running = listOf(
                        Running("c1", "agent", "Agent", "Map the manage op", LAUNCHED, task = "a1"),
                        Running("c2", "agent", "Agent", "Read the relay", LAUNCHED, task = "a2"),
                        Running("c3", "shell", "Bash", "npm run dev", LAUNCHED, task = "b1"),
                        Running("c4", "agent", "Agent", "not answered yet", LAUNCHED),
                        Running("c5", "agent", "Agent", "already over", LAUNCHED, task = "a3"),
                    ),
                ),
            ),
        )
        store.accept(ServerMsg.ConvoTasks(PANE_ID, listOf(Task("a1", "agent", title = "Explore"), Task("a3", "agent", state = "ended"))))
        assertEquals(
            listOf(Triple("a1", "Explore — Map the manage op", true), Triple("a2", "Read the relay", true), Triple("b1", "npm run dev", false)),
            launchesOf(store.pane(PANE_ID)).map { Triple(it.task.id, taskLabel(it.task), it.opens) },
        )
        val alone = KamprStore()
        alone.accept(ServerMsg.ConvoFacets(PANE_ID, Facets(running = listOf(Running("c4", "agent", "Agent", "not answered yet")))))
        assertEquals(listOf("c4" to false), launchesOf(alone.pane(PANE_ID)).map { it.task.id to it.opens })
    }

    // Reported from a wasm desktop: *"it covers the bottom of the conversation text"*. The strip is
    // drawn over the transcript, so the transcript has to be handed that much of its own box — the
    // same treatment the question card above it gets, and for the same reason.
    @Test
    fun theEndOfTheTranscriptIsNotUnderTheStrip() = runComposeUiTest {
        screen(running(*TWO, tall = true))
        assertTrue(
            onAllNodesWithText(LAST_LINE, substring = true).fetchSemanticsNodes().isNotEmpty(),
            "the transcript never reached its own end, so nothing here proves anything",
        )
        val strip = onNodeWithContentDescription(" running", substring = true).getUnclippedBoundsInRoot()
        val end = onNodeWithText(LAST_LINE, substring = true).getUnclippedBoundsInRoot()
        assertTrue(
            end.bottom <= strip.top,
            "the last line ends at ${end.bottom}, under a strip that starts at ${strip.top}",
        )

        // And opening it, which is the reader growing the thing that stands on the transcript.
        onNodeWithContentDescription(OPEN).performClick()
        waitForIdle()
        val open = onNodeWithContentDescription(" running", substring = true).getUnclippedBoundsInRoot()
        val stillThere = onNodeWithText(LAST_LINE, substring = true).getUnclippedBoundsInRoot()
        assertTrue(
            stillThere.bottom <= open.top,
            "opening the strip pulled the last line under it: ${stillThere.bottom} against ${open.top}",
        )
    }

    // The band belongs to a strip that is standing there. Nothing measures a composable that
    // returned before it drew anything, so the last size a strip reported is the size it keeps
    // once it is gone — and the transcript would have paid a band of its own foot to a strip that
    // was not there any more, for the rest of the pane's life.
    @Test
    fun theBandGoesBackToTheTranscriptWhenTheLastLaunchFinishes() = runComposeUiTest {
        val (store, pane) = paneWithStore(*TWO, tall = true)
        screen(pane)
        val strip = onNodeWithContentDescription(" running", substring = true).getUnclippedBoundsInRoot()
        val before = onNodeWithText(LAST_LINE, substring = true).getUnclippedBoundsInRoot()

        store.accept(ServerMsg.ConvoFacets(PANE_ID, Facets()))
        waitForIdle()
        assertEquals(
            0,
            onAllNodesWithContentDescription(" running", substring = true).fetchSemanticsNodes().size,
        )
        val after = onNodeWithText(LAST_LINE, substring = true).getUnclippedBoundsInRoot()
        assertTrue(
            after.bottom - before.bottom >= strip.height,
            "the strip left ${after.bottom - before.bottom} of its ${strip.height} behind it",
        )
    }

    // And it is gone when there is nothing in flight, rather than sitting there empty and taking a
    // band of a phone screen off the transcript.
    @Test
    fun aSessionWithNothingInFlightDrawsNoStripAtAll() = runComposeUiTest {
        screen(running())
        assertEquals(
            0,
            onAllNodesWithContentDescription(" running", substring = true).fetchSemanticsNodes().size,
        )
    }

    // The wire half: `running` is a new optional field, so a node that has never heard of it sends
    // a facets frame exactly as it does today and the client draws nothing.
    @Test
    fun aNodeThatSendsNoRunningFieldIsReadAsNothingRunning() {
        val frame = Wire.decode(
            """{"t":"convo.facets","pane":"$PANE_ID","facets":{"queued":[{"text":"next"}]}}""",
        ) as ServerMsg.ConvoFacets
        assertEquals(emptyList(), frame.facets.running)
        assertEquals(1, frame.facets.queued.size)

        val full = Wire.decode(
            """{"t":"convo.facets","pane":"$PANE_ID","facets":{"running":[
               {"call":"toolu_1","kind":"shell","name":"Bash","title":"the build","since":"$LAUNCHED"},
               {"call":"toolu_2","kind":"agent"}]}}""",
        ) as ServerMsg.ConvoFacets
        assertEquals(listOf("toolu_1", "toolu_2"), full.facets.running.map { it.call })
        assertEquals("the build", full.facets.running[0].title)
        assertNull(full.facets.running[1].title)
    }
}
