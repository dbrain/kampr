package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.v2.runSkikoComposeUiTest
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.UNSEEN_AFTER_MS
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.Turn
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val WORKER = "s1.s1"
private const val SECOND = "s1.s2"
private const val BOX = "Reply to the worker"
private const val SEND = "Send this reply to the worker"
private const val OPEN = "Open the conversation with Scout"
private const val OPEN_SECOND = "Open the conversation with Mend"
private const val BACK = "Back to the pane's own transcript"
private const val FINISHED = "This worker has finished"

private class WorkerIo(private val pane: PaneState) : PaneIo {
    val sent = mutableListOf<ClientMsg>()
    override var readOnly by mutableStateOf(false)
    var down = false

    override fun send(msg: ClientMsg) {
        if (down) pane.noteUndelivered() else sent += msg
    }

    override fun prefs(paneId: String) = PanePrefs()

    val said get() = sent.filterIsInstance<ClientMsg.ConvoSay>()
}

private class Workers(abilities: Abilities = Abilities(input = listOf("images", "workers")), steps: Int = 1) {
    val store = KamprStore()
    val pane = store.pane(PANE_ID)
    val io = WorkerIo(pane)
    var status: ConnectionStatus by mutableStateOf(ConnectionStatus.Live("full"))

    init {
        val launches = listOf(Block.Sub(WORKER, title = "Scout"), Block.Sub(SECOND, title = "Mend"))
        store.accept(ServerMsg.Convo(PANE_ID, "t1", false, listOf(Turn("t1", "assistant", blocks = launches))))
        store.accept(ServerMsg.ConvoAbilities(PANE_ID, abilities))
        tasks(Task(WORKER, "worker"), Task(SECOND, "worker"))
        for (worker in listOf(WORKER, SECOND)) {
            val turns = List(steps) { Turn("$worker-$it", if (it == 0) "user" else "assistant", blocks = listOf(Block.Md("$worker step $it"))) }
            store.accept(ServerMsg.Convo(PANE_ID, null, false, turns, fresh = true, sub = worker))
        }
    }

    fun tasks(vararg tasks: Task) = store.accept(ServerMsg.ConvoTasks(PANE_ID, tasks.toList()))

    fun answered(ok: Boolean, why: String? = null) = store.accept(ServerMsg.ConvoSaid(PANE_ID, WORKER, io.said.last().id, ok, why))

    fun reads(id: String, text: String) = store.accept(ServerMsg.ConvoTurn(PANE_ID, listOf(Turn(id, "user", blocks = listOf(Block.Md(text)))), sub = WORKER))

    fun works(steps: Int) = store.accept(
        ServerMsg.ConvoTurn(PANE_ID, List(steps) { Turn("z$it", "assistant", blocks = listOf(Block.Md("after $it"))) }, sub = WORKER),
    )
}

@Composable
private fun Screen(workers: Workers) {
    CompositionLocalProvider(
        LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
        LocalPaneIo provides workers.io,
        LocalConnectionStatus provides workers.status,
    ) {
        Box(Modifier.fillMaxSize()) { ConversationView(workers.pane, demoInfo(), Modifier.fillMaxSize()) }
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.open(workers: Workers) {
    setContent { Screen(workers) }
    press(OPEN)
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.press(label: String) {
    onNodeWithContentDescription(label).performClick()
    waitForIdle()
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.say(words: String) {
    onNodeWithContentDescription(BOX).performTextInput(words)
    press(SEND)
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.count(text: String) = onAllNodesWithText(text, ignoreCase = true).fetchSemanticsNodes().size

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.labelled(label: String) = onAllNodesWithContentDescription(label).fetchSemanticsNodes().size

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.typed(label: String) = onNodeWithContentDescription(label).fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text

@OptIn(ExperimentalTestApi::class)
class WorkerReplyTest {
    @Test
    fun aRunningWorkerIsWrittenToUnderAFreshIdAndTheMessageStandsAtOnce() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        say("use tabs")
        say("and hurry")
        assertEquals(
            listOf(ClientMsg.ConvoSay(PANE_ID, WORKER, "use tabs", ""), ClientMsg.ConvoSay(PANE_ID, WORKER, "and hurry", "")),
            workers.io.said.map { it.copy(id = "") },
        )
        assertEquals(2, workers.io.said.map { it.id }.distinct().size)
        assertEquals(listOf(1, 1, 2), listOf(count("use tabs"), count("and hurry"), count("sending…")))
        assertEquals("", typed(BOX))
        assertTrue(workers.pane.sends.all.isEmpty(), "it was filed as the pane's own")
    }

    @Test
    fun handedOverItIsTheReadersOwnTurnUntilTheWorkersRecordTakesItsPlace() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        say("use tabs")
        workers.answered(ok = true)
        waitForIdle()
        assertEquals(listOf(1, 0, 0), listOf(count("use tabs"), count("sending…"), labelled("Resend this reply")))
        workers.reads("u9", "use tabs")
        waitForIdle()
        assertEquals(1, count("use tabs"), "the record and the card are both drawn, or neither")
        assertTrue(workers.pane.sub(WORKER).sends.all.isEmpty())
    }

    @Test
    fun aRefusalSaysWhyAndIsResentUnderItsOwnIdOrDismissed() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        say("use tabs")
        workers.answered(ok = false, why = "it has finished (completed)")
        waitForIdle()
        assertEquals(listOf(1, 1), listOf(count("not delivered"), count("it has finished (completed)")))

        press("Resend this reply")
        assertEquals(2, workers.io.said.size)
        assertEquals(1, workers.io.said.distinct().size, "a second try went as another message")
        assertEquals(listOf(1, 0), listOf(count("sending…"), count("it has finished (completed)")))

        workers.answered(ok = false, why = "still finished")
        waitForIdle()
        press("Dismiss this reply")
        assertEquals(0, count("use tabs"))
    }

    @Test
    fun aMessageWithNoAnswerStopsSayingItIsSending() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        say("use tabs")
        mainClock.advanceTimeBy(UNSEEN_AFTER_MS + 1_000)
        waitForIdle()
        assertEquals(listOf(0, 1), listOf(count("sending…"), count("not seen yet")))
        workers.answered(ok = true)
        waitForIdle()
        assertEquals(0, count("not seen yet"), "a late answer was not taken")
    }

    @Test
    fun aSocketThatDropsMidSendOffersItAgain() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        say("use tabs")
        workers.store.markStale()
        workers.status = ConnectionStatus.Offline("the wifi went", 1_000)
        waitForIdle()
        assertEquals(listOf(0, 1), listOf(count("sending…"), count("not seen yet")))
        onNodeWithContentDescription(BOX).performTextInput("offline")
        onNodeWithContentDescription(SEND).assertIsNotEnabled()
        workers.status = ConnectionStatus.Live("full")
        waitForIdle()
        press("Resend this reply")
        assertEquals(1, workers.io.said.map { it.id }.distinct().size)
        workers.answered(ok = true)
        waitForIdle()
        assertEquals(listOf(1, 0), listOf(count("use tabs"), count("not seen yet")))
    }

    @Test
    fun aMessageThatNeverLeftTheDeviceSaysSo() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        workers.io.down = true
        say("use tabs")
        assertEquals(1, count("not delivered"))
    }

    @Test
    fun sendingGoesToTheEndFromWhereverTheReaderWas() = runComposeUiTest {
        val workers = Workers(steps = 60)
        open(workers)
        onAllNodes(hasScrollAction())[0].performTouchInput {
            swipeDown()
            swipeDown()
        }
        waitForIdle()
        assertEquals(1, labelled("Go to the end of the transcript"), "the swipe moved nothing")
        say("use tabs")
        onNodeWithText("use tabs").assertIsDisplayed()
        workers.works(30)
        waitForIdle()
        onNodeWithText("use tabs").assertIsDisplayed()
        onNodeWithText("after 29").assertIsDisplayed()
    }

    @Test
    fun whatIsHalfTypedIsKeptPerWorkerAndApartFromThePanesOwn() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        onNodeWithContentDescription(BOX).performTextInput("half a thought")
        press(BACK)
        assertEquals("", typed("Reply to claude"))
        press(OPEN_SECOND)
        assertEquals("", typed(BOX))
        onNodeWithContentDescription(BOX).performTextInput("another")
        press(BACK)
        press(OPEN)
        assertEquals("half a thought", typed(BOX))

        val launch = Turn("z1", "assistant", blocks = listOf(Block.Sub(SECOND, title = "Deep")))
        workers.store.accept(ServerMsg.ConvoTurn(PANE_ID, listOf(launch), sub = WORKER))
        waitForIdle()
        press("Open the conversation with Deep")
        assertEquals("another", typed(BOX), "one worker's words were left in the box of the one it launched")
    }

    @Test
    fun theFootStandsClearOfTheBarsAndTheTranscriptOfTheFoot() {
        for ((width, height, bars) in listOf(
            Triple(390.dp, 844.dp, SafeArea(top = 44.dp, bottom = 46.dp)),
            Triple(844.dp, 390.dp, SafeArea(top = 0.dp, bottom = 24.dp, left = 44.dp)),
            Triple(1280.dp, 800.dp, SafeArea(0.dp, 0.dp)),
        )) {
            runSkikoComposeUiTest(Size(width.value, height.value), Density(1f)) {
                val workers = Workers(steps = 60)
                setContent { CompositionLocalProvider(LocalSafeArea provides bars) { Screen(workers) } }
                press(OPEN)
                fun bounds(label: String) = onNodeWithContentDescription(label).getUnclippedBoundsInRoot()
                val at = "${width}x$height"
                onAllNodes(hasScrollAction())[0].performTouchInput { swipeDown() }
                waitForIdle()
                say("use tabs")
                workers.answered(ok = false, why = "the worker s1.s1 cannot be messaged: it has finished (completed)")
                waitForIdle()
                val dismiss = bounds("Dismiss this reply")
                val why = onNodeWithText("cannot be messaged", substring = true).getUnclippedBoundsInRoot()
                val box = bounds(BOX)
                val words = onNodeWithText("use tabs").getUnclippedBoundsInRoot()
                assertTrue(why.top >= words.bottom && why.top >= dismiss.bottom, "the reason is not under the words at $at: $why, $words, $dismiss")
                val resend = bounds("Resend this reply")
                assertTrue(resend.right <= dismiss.left, "two presses share a place at $at: $resend, $dismiss")
                assertTrue(why.left >= bars.left && bounds(BACK).left >= bars.left, "under the side bar at $at")
                assertTrue(dismiss.bottom <= box.top, "the last card is under the box at $at: $dismiss, $box")
                assertTrue(bounds(SEND).bottom <= height - bars.bottom, "the send is under the bottom bar at $at")
                assertTrue(box.left >= bars.left && bounds(SEND).right <= width - bars.right, "the box is under a side bar at $at")
                workers.tasks()
                waitForIdle()
                val finished = onNodeWithText(FINISHED).getUnclippedBoundsInRoot()
                assertTrue(finished.bottom <= height - bars.bottom, "the finished line is under the bar at $at: $finished")
                assertTrue(bounds("Dismiss this reply").bottom <= finished.top, "the last card is under the finished line at $at")
                workers.store.accept(ServerMsg.ConvoAbilities(PANE_ID, Abilities()))
                waitForIdle()
                assertTrue(bounds("Dismiss this reply").bottom <= height - bars.bottom, "the last card is under the bar at $at: ${bounds("Dismiss this reply")}")
            }
        }
    }

    @Test
    fun aWorkerThatFinishedHasALineWhereItsBoxWas() = runComposeUiTest {
        val workers = Workers()
        open(workers)
        for (ended in listOf(emptyArray(), arrayOf(Task(WORKER, "worker", state = "ended")))) {
            workers.tasks(Task(WORKER, "worker"))
            waitForIdle()
            assertEquals(listOf(1, 0), listOf(labelled(BOX), count(FINISHED)))
            workers.tasks(*ended)
            waitForIdle()
            assertEquals(listOf(0, 1), listOf(labelled(BOX), count(FINISHED)))
        }
    }

    @Test
    fun nothingIsDrawnWhereNothingCouldBeSent() = runComposeUiTest {
        val mute = Workers(abilities = Abilities(input = listOf("images", "unqueue")))
        val reader = Workers().also { it.io.readOnly = true }
        var workers by mutableStateOf(mute)
        setContent { key(workers) { Screen(workers) } }
        for (case in listOf(mute, reader)) {
            workers = case
            waitForIdle()
            press(OPEN)
            for (tasks in listOf(arrayOf(Task(WORKER, "worker")), emptyArray())) {
                case.tasks(*tasks)
                waitForIdle()
                assertEquals(listOf(1, 0, 0), listOf(labelled(BACK), labelled(BOX), count(FINISHED)))
            }
        }
    }
}
