package dev.kampr.conversation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.wire.Control
import dev.kampr.shared.wire.ControlOption
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val STOP = "Stop the running turn"
private const val SEND = "Send this reply"

private val MODE = Control(
    "mode",
    "Mode",
    "choice",
    JsonPrimitive("bypassPermissions"),
    listOf(ControlOption("default", "Default"), ControlOption("bypassPermissions", "Full access")),
)
private val MODEL = Control("model", "Model", "choice", JsonPrimitive("opus"), listOf(ControlOption("opus", "Opus 5.5")))

@OptIn(ExperimentalTestApi::class)
class ComposerToolsTest {
    private fun pane(vararg controls: Control): PaneState {
        val store = KamprStore()
        store.accept(ServerMsg.ConvoControls(PANE_ID, controls.toList()))
        return store.pane(PANE_ID)
    }

    @Composable
    private fun Box(onStop: (() -> Unit)?, onTool: (String?) -> Unit = {}, tools: ComposerTools? = null, short: Boolean = false, sent: (String) -> Unit = {}) {
        CompositionLocalProvider(
            LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
            LocalTouch provides if (short) LANDSCAPE_TOUCH else LocalTouch.current,
        ) {
            Composer(agent = "claude", enabled = true, onSend = sent, tools = tools, onTool = onTool, onStop = onStop)
        }
    }

    @Test
    fun theChipsSayWhatTheSettingsAreAndOneThatActsUnaskedIsLoud() {
        val tools = assertNotNull(toolsOf(pane(MODE, MODEL)))
        assertEquals("Full access", tools.permission?.says)
        assertEquals(true, tools.permission?.loose)
        assertEquals("Opus 5.5", tools.session?.says)
        val asking = toolsOf(pane(MODE.copy(value = JsonPrimitive("default"))))
        assertFalse(assertNotNull(asking?.permission).loose)
        assertNull(toolsOf(pane()))
    }

    @Test
    fun aChipOpensTheSettingItNames() = runComposeUiTest {
        val opened = mutableListOf<String?>()
        setContent { Box(null, opened::add, toolsOf(pane(MODE, MODEL))) }
        onNodeWithContentDescription("Mode, Full access", substring = true).performClick()
        onNodeWithContentDescription("Open the session details", substring = true).performClick()
        assertEquals(listOf<String?>("mode", "model"), opened)
    }

    // A terminal's Claude has one control, its mode, and no setting to move the model by: a second
    // chip opening the mode's own sheet is a door to the same room.
    @Test
    fun aModelOnlyTheTranscriptNamesIsSaidAndOpensNothing() = runComposeUiTest {
        val store = KamprStore()
        store.accept(ServerMsg.ConvoControls(PANE_ID, listOf(MODE)))
        store.accept(Wire.decode("""{"t":"convo.facets","pane":"$PANE_ID","facets":{"model":"Opus 5.5"}}""")!!)
        val tools = assertNotNull(toolsOf(store.pane(PANE_ID)))
        setContent { Box(null, tools = tools) }
        onNodeWithContentDescription("Model, Opus 5.5").assertExists().assertHasNoClickAction()
        assertEquals(0, onAllNodesWithContentDescription("Open the session details", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun theModelSitsOnTheLineOfTheModeAndTheStop() = runComposeUiTest {
        val store = KamprStore()
        store.accept(ServerMsg.ConvoControls(PANE_ID, listOf(MODE)))
        store.accept(Wire.decode("""{"t":"convo.facets","pane":"$PANE_ID","facets":{"model":"Opus 5.5"}}""")!!)
        setContent { Box({}, tools = assertNotNull(toolsOf(store.pane(PANE_ID)))) }
        fun middle(said: String) = onNodeWithContentDescription(said, substring = true).getUnclippedBoundsInRoot().let { (it.top + it.bottom) / 2 }
        val stop = middle(STOP)
        for (said in listOf("Model, Opus 5.5", "Mode, Full access")) {
            assertTrue((middle(said) - stop).value in -0.5f..0.5f, "$said stands at ${middle(said)}, the stop at $stop")
        }
    }

    @Test
    fun noModelAndNothingButTheModeBehindItIsNoChip() {
        val tasks = ServerMsg.ConvoTasks(PANE_ID, listOf(SEAM_TASKS.last()))
        for (frames in listOf(emptyList(), listOf(tasks))) {
            val store = KamprStore()
            store.accept(ServerMsg.ConvoControls(PANE_ID, listOf(MODE)))
            frames.forEach { store.accept(it) }
            assertNull(assertNotNull(toolsOf(store.pane(PANE_ID))).session)
        }
        val alone = KamprStore().also { it.accept(tasks) }
        assertEquals("Session", toolsOf(alone.pane(PANE_ID))?.session?.says, "with no mode chip it is the one way in")
    }

    @Test
    fun theSettingOutranksTheTranscriptAndCommandsStayReachable() {
        val store = KamprStore()
        store.accept(ServerMsg.ConvoControls(PANE_ID, listOf(MODE, MODEL)))
        store.accept(Wire.decode("""{"t":"convo.facets","pane":"$PANE_ID","facets":{"model":"claude-sonnet-5-5"}}""")!!)
        assertEquals("Opus 5.5", toolsOf(store.pane(PANE_ID))?.session?.says)
        store.accept(ServerMsg.ConvoControls(PANE_ID, listOf(MODE, MODEL.copy(id = "effort", label = "Effort"))))
        val chip = assertNotNull(toolsOf(store.pane(PANE_ID))?.session)
        assertEquals("claude-sonnet-5-5" to true, chip.says to chip.opens)
    }

    @Test
    fun theSendEndsAtTheCardsRightEdgeWhateverStandsBesideIt() {
        for (controls in listOf(emptyList(), listOf(MODE), listOf(MODEL), listOf(MODE, MODEL))) {
            runComposeUiTest {
                setContent { Box(null, tools = toolsOf(pane(*controls.toTypedArray()))) }
                val send = onNodeWithContentDescription(SEND, substring = true).getUnclippedBoundsInRoot()
                val screen = onNodeWithContentDescription("Reply to", substring = true).getUnclippedBoundsInRoot()
                assertTrue(send.right >= screen.right - 2.dp, "${controls.map { it.id }}: ${send.right} of ${screen.right}")
            }
        }
    }

    @Test
    fun stopStandsInTheSendsPlaceWhileTheBoxIsEmptyAndBesideItOtherwise() = runComposeUiTest {
        setContent { Box({}) }
        onNodeWithContentDescription(STOP).assertExists()
        onNodeWithContentDescription(SEND, substring = true).assertDoesNotExist()
        onNode(hasSetTextAction()).performTextInput("and the tests")
        onNodeWithContentDescription(STOP).assertExists()
        onNodeWithContentDescription(SEND, substring = true).assertExists()
    }

    // The send empties the box, and the stop is drawn where the send was.
    @Test
    fun aSecondTapOnTheSendDoesNotStopTheTurn() = runComposeUiTest {
        var stops = 0
        val sent = mutableListOf<String>()
        mainClock.autoAdvance = false
        setContent { Box({ stops++ }, sent = { sent += it }) }
        mainClock.advanceTimeByFrame()
        onNode(hasSetTextAction()).performTextInput("go")
        mainClock.advanceTimeBy(100)
        onNodeWithContentDescription(SEND, substring = true).performClick()
        mainClock.advanceTimeBy(100)
        assertEquals(listOf("go"), sent)
        assertEquals(0, onAllNodesWithContentDescription(STOP).fetchSemanticsNodes().size)
        mainClock.advanceTimeBy(700)
        onNode(hasSetTextAction()).performTextInput("again")
        mainClock.advanceTimeBy(100)
        onNodeWithContentDescription(SEND, substring = true).performClick()
        mainClock.advanceTimeBy(500)
        assertEquals(0, onAllNodesWithContentDescription(STOP).fetchSemanticsNodes().size, "the guard ran out on the first send's clock")
        mainClock.advanceTimeBy(1_500)
        onNodeWithContentDescription(STOP).performClick()
        mainClock.advanceTimeBy(100)
        onNodeWithContentDescription(STOP).performClick()
        assertEquals(1, stops)
    }

    @Test
    fun aShortWindowKeepsTheBoxAndItsToolsOnOneRow() = runComposeUiTest {
        setContent { Box({}, tools = toolsOf(pane(MODE, MODEL)), short = true) }
        val field = onNodeWithContentDescription("Reply to", substring = true).getUnclippedBoundsInRoot()
        val stop = onNodeWithContentDescription(STOP).getUnclippedBoundsInRoot()
        assertTrue(stop.top < field.bottom && field.top < stop.bottom, "${field.top}..${field.bottom} and ${stop.top}..${stop.bottom}")
    }
}
