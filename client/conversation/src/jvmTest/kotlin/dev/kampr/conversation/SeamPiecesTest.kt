package dev.kampr.conversation

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.Action
import dev.kampr.shared.wire.ArgSpec
import dev.kampr.shared.wire.Billing
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Control
import dev.kampr.shared.wire.ControlOption
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.Limits
import dev.kampr.shared.wire.LiveTool
import dev.kampr.shared.wire.LiveTurn
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.SessionFacts
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.TaskEnd
import dev.kampr.shared.wire.Trouble
import dev.kampr.shared.wire.TroubleFix
import dev.kampr.shared.wire.TroubleRetry
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val CODEX = Abilities(input = listOf("queuenext", "sendnow"), steer = listOf("interrupt"), asks = listOf("permission"), facts = listOf("limits"))
private val MUFFIT = Abilities(input = listOf("images", "slash", "unqueue"), steer = listOf("interrupt"), facts = listOf("billing", "context"))
private val TERMINAL = Abilities(asks = listOf("permission"), facts = listOf("trouble"))

private val FACTS = arrayOf<ServerMsg>(
    ServerMsg.ConvoSession(PANE_ID, SessionFacts("s1", model = "claude-sonnet-4-5", billing = Billing(provider = "Anthropic"))),
    ServerMsg.ConvoLimits(PANE_ID, Limits("Max 5x", JsonPrimitive(72), "2026-11-27T14:30:00Z")),
)

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.texts(): List<String> = onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Text), useUnmergedTree = true)
    .fetchSemanticsNodes()
    .flatMap { node -> node.config[SemanticsProperties.Text].map { it.text } }

@OptIn(ExperimentalTestApi::class)
class SeamPiecesTest {
    // A muffit pane's reply box said "billed by" and the provider its model already named.
    @Test
    fun whoPaysIsASymbolOnlyWhenItIsUnusualAndAPressSaysTheRest() {
        for ((billing, said) in listOf(
            Billing(provider = "Anthropic") to null,
            Billing(provider = "Anthropic", key = "work") to "Billed to a key",
            Billing(provider = "Anthropic", rateLimited = true) to "Rate-limited",
        )) {
            runComposeUiTest {
                val session = ServerMsg.ConvoSession(PANE_ID, SessionFacts("s1", model = "claude-sonnet-4-5", billing = billing))
                seamView(PORTRAIT, seamPane(session, FACTS[1]))
                assertEquals(billing.rateLimited, texts().none { "Max 5x" in it }, "${texts()}")
                assertTrue(texts().none { "Anthropic" in it || "work" in it || "imited" in it }, texts().toString())
                val marks = onAllNodesWithContentDescription("Show the usage", substring = true)
                assertEquals(if (said == null) 0 else 1, marks.fetchSemanticsNodes().size, "$billing")
                if (said != null) {
                    onNodeWithContentDescription("$said. Show the usage").performClick()
                    waitForIdle()
                    assertTrue(texts().containsAll(listOfNotNull("Usage", said, "Anthropic", billing.key, "Max 5x", "72%")), texts().toString())
                }
            }
        }
    }

    // The buttons said "Run" or a bare "…", which read as a word cut short, and a command with both
    // arguments and a confirm was confirmed before it could be filled in.
    @Test
    fun aCommandsRowRunsItAndAsksForWhatItNeedsFirst() = runComposeUiTest {
        val actions = listOf(
            Action("cost", "/cost", "Show this session's tokens and cost"),
            Action("rewind", "/rewind", "Go back to an earlier message", listOf(ArgSpec("to_seq", "Message", false)), confirm = "The work after it is moved to a backup."),
            Action("revert", "/revert", "Put back every file", confirm = "Every file goes back."),
        )
        val pane = seamPane(ServerMsg.ConvoActions(PANE_ID, actions), ServerMsg.ConvoActed(PANE_ID, "cost", true, "2 cents"))
        fun sent() = RecordingIo.sent.filterIsInstance<ClientMsg.ConvoAct>().map { it.action to it.args.toString() }
        RecordingIo.sent.clear()
        seamScreen(PORTRAIT) { SessionSheet(pane, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        assertTrue(texts().containsAll(listOf("/cost", "Show this session's tokens and cost", "/cost: 2 cents")), texts().toString())
        assertTrue(texts().none { it == "Run" || it == "…" }, texts().toString())

        onNodeWithContentDescription("Run /cost").performClick()
        assertEquals(listOf("cost" to "{}"), sent())

        onNodeWithContentDescription("Fill in /rewind").performClick()
        waitForIdle()
        assertTrue("The work after it is moved to a backup." !in texts(), "confirmed before it is filled in")
        onNodeWithContentDescription("Message").performTextInput("12")
        onNodeWithText("Run /rewind").performClick()
        waitForIdle()
        assertEquals(1, sent().size, "sent before it was confirmed")
        onNodeWithText("Confirm").performClick()
        assertEquals("rewind" to """{"to_seq":"12"}""", sent().last())

        waitForIdle()
        onNodeWithContentDescription("Run /revert").performClick()
        waitForIdle()
        onNodeWithText("Cancel").performClick()
        assertEquals(2, sent().size)
    }

    // hl-permission-phone.png: a headless agent's question said it was answered by keys into a
    // pane it does not have. An older node's "transcript" and "screen" keep their words.
    @Test
    fun aConversationSourcesQuestionSaysItIsAnsweredDirectly() {
        val cases = listOf(
            "conversation" to "Asked by claude, and answered to it directly.",
            "transcript" to "Read from the transcript, answered by keys into the pane.",
            "screen" to "Read from the pane, answered by keys into the pane.",
        )
        for ((source, said) in cases) {
            runComposeUiTest {
                seamView(PORTRAIT, seamPane(INDENT_ASK.copy(source = source)))
                assertEquals(1, onAllNodesWithText(said).fetchSemanticsNodes().size, "$source: ${texts().filter { "answer" in it }}")
            }
        }
    }

    // hl-running-queued-live-phone.png: a live call was drawn as a bare "Bash", its command never.
    @Test
    fun aLiveToolSaysWhatItIsRunning() = runComposeUiTest {
        val live = LiveTurn("Running the tests.", tools = listOf(LiveTool("t1", "Bash", """{"command":"cargo test -p kampr-node --lib""")))
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoState(PANE_ID, "running"), ServerMsg.ConvoLive(PANE_ID, live)))
        assertTrue(texts().any { "cargo test -p kampr-node --lib" in it }, texts().toString())
    }

    // The queue was drawn above the turn in flight, which read as already answered.
    @Test
    fun theQueueIsDrawnUnderTheTurnInFlight() = runComposeUiTest {
        seamView(
            PORTRAIT,
            seamPane(
                ServerMsg.ConvoState(PANE_ID, "running"),
                ServerMsg.ConvoLive(PANE_ID, LiveTurn("I'll start by reading the relay.")),
                ServerMsg.ConvoFacets(PANE_ID, Facets(queued = listOf(Queued("and then run the client gate too")))),
            ),
        )
        val liveTop = onNodeWithText("I'll start by reading the relay.", substring = true, useUnmergedTree = true).getUnclippedBoundsInRoot().top
        val queuedTop = onNodeWithText("and then run the client gate too", substring = true, useUnmergedTree = true).getUnclippedBoundsInRoot().top
        assertTrue(queuedTop > liveTop, "queued at $queuedTop, the live turn at $liveTop")
    }

    // A source that takes a message back is told each one under an id, and the card it sent has a
    // Remove that names that id and puts the words back in the box.
    @Test
    fun aQueuedMessageCanBeTakenBackWhereTheSourceSaysSo() = runComposeUiTest {
        RecordingIo.sent.clear()
        val store = seamStore(ServerMsg.ConvoState(PANE_ID, "running"))
        val pane = store.pane(PANE_ID)
        pane.draft = "and then run the client gate too"
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Queue this reply", substring = true).performClick()
        waitForIdle()
        val sent = RecordingIo.sent.filterIsInstance<ClientMsg.InputText>().single()
        assertEquals("next", sent.queue)
        val id = requireNotNull(sent.id) { "no id the queue can name" }
        onNodeWithContentDescription("Take this queued message back").performClick()
        waitForIdle()
        assertEquals(listOf(ClientMsg.InputUnqueue(PANE_ID, id)), RecordingIo.sent.filterIsInstance<ClientMsg.InputUnqueue>())
        assertEquals("", pane.draft, "it may still be read")
        assertTrue(texts().any { it.equals("taking back…", ignoreCase = true) }, texts().toString())
        assertEquals(0, onAllNodesWithContentDescription("Take this queued message back").fetchSemanticsNodes().size, "asked for twice")
        pane.draft = "typed since"
        store.accept(ServerMsg.ConvoInput(PANE_ID, id, "withdrawn"))
        waitForIdle()
        assertEquals("and then run the client gate too\n\ntyped since", pane.draft)
        assertEquals(0, pane.sends.all.size)
    }

    // The report of 2026-11-30: a message the source had taken was drawn as removed, then sent.
    @Test
    fun aMessageTooLateToTakeBackStaysAndSaysSo() = runComposeUiTest {
        RecordingIo.sent.clear()
        val store = seamStore(ServerMsg.ConvoState(PANE_ID, "running"))
        val pane = store.pane(PANE_ID)
        pane.draft = "one more thing"
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Queue this reply", substring = true).performClick()
        waitForIdle()
        val id = requireNotNull(RecordingIo.sent.filterIsInstance<ClientMsg.InputText>().single().id)
        store.accept(ServerMsg.ConvoInput(PANE_ID, id, "queued"))
        waitForIdle()
        assertTrue(texts().any { it.equals("queued", ignoreCase = true) }, texts().toString())
        onNodeWithContentDescription("Take this queued message back").performClick()
        store.accept(ServerMsg.ConvoInput(PANE_ID, id, "kept", "muffit had already taken it"))
        waitForIdle()
        assertEquals("", pane.draft)
        onNodeWithText("one more thing", useUnmergedTree = true).assertExists()
        onNodeWithText("muffit had already taken it", useUnmergedTree = true).assertExists()
    }

    @Test
    fun aTakeBackNobodyAnswersGoesBackToQueued() = runComposeUiTest {
        RecordingIo.sent.clear()
        val pane = seamPane(ServerMsg.ConvoState(PANE_ID, "running"))
        pane.draft = "one more thing"
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Queue this reply", substring = true).performClick()
        waitForIdle()
        onNodeWithContentDescription("Take this queued message back").performClick()
        mainClock.advanceTimeBy(10_000)
        waitForIdle()
        assertEquals("", pane.draft)
        onNodeWithText("no answer, so it may still be read", useUnmergedTree = true).assertExists()
        onNodeWithContentDescription("Take this queued message back").assertExists()
    }

    // The button stood outside the bubble, under it.
    @Test
    fun whatCanBeDoneAboutAMessageIsInItsBubble() = runComposeUiTest {
        val pane = seamPane(ServerMsg.ConvoState(PANE_ID, "running"))
        pane.draft = "one more thing"
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Queue this reply", substring = true).performClick()
        waitForIdle()
        val words = onNodeWithText("one more thing", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val glyph = onNodeWithContentDescription("Take this queued message back").getUnclippedBoundsInRoot()
        assertTrue((glyph.top + glyph.bottom) / 2 < words.top, "at $glyph, under or beside the words at $words")
        assertTrue(glyph.bottom - glyph.top >= LANDSCAPE_TOUCH, "a target of ${glyph.bottom - glyph.top}")
    }

    @Test
    fun aSourceWithoutUnqueueOffersNoRemove() = runComposeUiTest {
        RecordingIo.sent.clear()
        val pane = seamPane(ServerMsg.ConvoState(PANE_ID, "running"), abilities = CODEX)
        pane.draft = "one more thing"
        seamView(PORTRAIT, pane)
        onNodeWithContentDescription("Queue this reply", substring = true).performClick()
        waitForIdle()
        assertEquals(0, onAllNodesWithContentDescription("Take this queued message back").fetchSemanticsNodes().size)
    }

    // hl-session-sheet-phone.png: the raw value, a Change that opened nothing, and the current
    // option drawn fainter than the rest.
    @Test
    fun aChoiceSaysItsOptionsNameAndMarksTheCurrentOne() = runComposeUiTest {
        val control = Control(
            "permission",
            "Permissions",
            "choice",
            JsonPrimitive("acceptEdits"),
            listOf(ControlOption("default", "Default"), ControlOption("acceptEdits", "Accept edits")),
        )
        val pane = seamPane(ServerMsg.ConvoControls(PANE_ID, listOf(control)))
        seamScreen(PORTRAIT) { SessionSheet(pane, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        assertEquals(0, texts().count { it == "acceptEdits" }, "the raw value is drawn")
        assertEquals(0, onAllNodesWithContentDescription("Change Permissions").fetchSemanticsNodes().size, "a Change that opens nothing")
        assertEquals(1, texts().count { it == "✓" }, "the current option is not ticked")
    }

    // "retry in 32s" stood still, and "held until" and "resets" were ISO stamps.
    @Test
    fun timesCountDownInTheReadersOwnClock() = runComposeUiTest {
        mainClock.autoAdvance = false
        var now = SEAM_NOW
        val trouble = Trouble("api", "API overloaded (529)", retry = TroubleRetry(2, 10, 8_000), fix = TroubleFix.Wait("2026-11-27T14:30:00Z"))
        val pane = seamPane(ServerMsg.ConvoTrouble(PANE_ID, trouble), *FACTS)
        seamScreen(PORTRAIT) { ConversationView(pane, demoInfo(status = "idle", converses = true), Modifier, clock = { now }) }
        assertTrue(texts().any { "retry 2 of 10 in 8s" in it }, texts().toString())
        now += 3_000
        mainClock.advanceTimeBy(3_100)
        waitForIdle()
        val said = texts()
        assertTrue(said.any { "retry 2 of 10 in 5s" in it }, said.toString())
        assertTrue(said.none { "2026-11-27T14:30" in it }, "an ISO stamp is drawn: $said")
        assertTrue(said.any { Regex("""held until [^(]*\d\d:\d\d \(in 2h 29m\)""").containsMatchIn(it) }, said.toString())
        assertTrue(said.any { Regex("""resets in 2h 29m \([^)]*\d\d:\d\d\)""").containsMatchIn(it) }, said.toString())
    }

    // tc-subagent-from-task.png: "agent — Explore — Map…", the task's kind taken for an agent type.
    @Test
    fun aSubagentOpenedFromItsTaskIsTitledByTheTaskAlone() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS)))
        onNodeWithContentDescription("Show the activity").performClick()
        waitForIdle()
        onNodeWithContentDescription("Open Explore — Map the manage op end-to-end path").performClick()
        waitForIdle()
        assertTrue(texts().any { it.startsWith("Explore — Map") }, texts().toString())
        assertTrue(texts().none { it.startsWith("agent — ") }, texts().filter { "Explore" in it }.toString())
    }

    // The folded bar said "3 running" and nothing of what.
    @Test
    fun theFoldedTaskBarNamesTheNewestTask() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS)))
        assertTrue(texts().any { it.startsWith("· cargo test --workspace") }, texts().toString())
    }

    // tc-task-sheet.png: the subtitle was the pane's raw id.
    @Test
    fun theTaskSheetSaysHowLongItHasRun() = runComposeUiTest {
        val pane = seamPane(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS))
        seamScreen(PORTRAIT) { TaskOutputSheet(pane, SEAM_TASKS[1], RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        val said = texts()
        assertTrue(said.contains("shell · running 8m 6s"), said.toString())
        assertTrue(said.none { PANE_ID in it }, said.toString())
    }

    // A phone's task sheet stood at "waiting for output" for a shell that ended two hours before.
    @Test
    fun theTaskSheetSaysWhatBecameOfOutputThatDidNotCome() = runComposeUiTest {
        val task = SEAM_TASKS[1]
        val store = seamStore(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS))
        val pane = store.pane(PANE_ID)
        RecordingIo.sent.clear()
        seamScreen(PORTRAIT) { TaskOutputSheet(pane, task, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        fun says(words: String) {
            waitForIdle()
            assertTrue(texts().contains(words), "$words: ${texts()}")
        }
        fun asked() = RecordingIo.sent.count { it == ClientMsg.ConvoFollow(PANE_ID, task.id, 0) }
        says("waiting for output")
        assertEquals(1, asked())
        store.accept(ServerMsg.Failure("not_found", "no conversation open for this pane", PANE_ID))
        says("its output could not be opened")
        assertEquals(null, store.failure.value)

        store.accept(ServerMsg.ConvoAbilities(PANE_ID, SEAM_HEADLESS))
        waitForIdle()
        assertEquals(2, asked(), "a conversation opened again has no follow in it")
        says("waiting for output")
        store.accept(ServerMsg.ConvoTask(PANE_ID, task.id, 4096, "tail line\n", start = true))
        says("tail line")
        says("earlier output is not shown")
        store.accept(ServerMsg.ConvoTask(PANE_ID, task.id, 0, "", start = true, ended = TaskEnd(true, "its output is gone")))
        says("ended: its output is gone")
        assertTrue(texts().none { it == "waiting for output" || it == "no output" }, texts().toString())
        store.accept(ServerMsg.ConvoTask(PANE_ID, task.id, 0, "", start = true, ended = TaskEnd(true)))
        says("no output")
    }

    // An operator's screenshot of a muffit pane: the facts were drawn under the gesture handle, below
    // a composer that had already paid for it, and Stop stood in a band of its own with its word at
    // the top of the pill.
    @Test
    fun theReplyCardIsTheLastThingClearOfTheSystemBarsAndTheFactsAreInIt() = runComposeUiTest {
        seamScreen(PORTRAIT) {
            CompositionLocalProvider(LocalSafeArea provides SafeArea(top = 44.dp, bottom = 46.dp)) {
                ConversationView(seamPane(ServerMsg.ConvoState(PANE_ID, "running"), *FACTS), demoInfo(status = "working", converses = true), Modifier.fillMaxSize())
            }
        }
        val floor = onRoot().getUnclippedBoundsInRoot().bottom - 46.dp
        val field = onNodeWithContentDescription("Reply to", substring = true).getUnclippedBoundsInRoot()
        val stop = onNodeWithContentDescription("Stop the running turn").getUnclippedBoundsInRoot()
        val facts = onNodeWithText("Max 5x", substring = true, useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(stop.bottom <= floor && floor - stop.bottom < 16.dp, "the tools end at ${stop.bottom} and the bars start at $floor")
        assertTrue(field.bottom <= stop.top, "the box and its tools are not two rows")
        assertTrue(facts.bottom <= field.top && field.top - facts.bottom < 32.dp, "the facts end at ${facts.bottom}, not just over the box at ${field.top}")
        assertTrue(stop.height >= 44.dp, "${stop.height}")
        assertEquals(0, onAllNodesWithText("turn running").fetchSemanticsNodes().size)
    }

    @Test
    fun theFooterIsNotDrawnWithNothingInIt() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(abilities = TERMINAL))
        assertEquals(0, onAllNodesWithContentDescription("Open the session details", substring = true).fetchSemanticsNodes().size)
        assertEquals(0, onAllNodesWithContentDescription("Stop the running turn").fetchSemanticsNodes().size)
    }

    // "0 running", with a chevron, over the last line of the transcript.
    @Test
    fun tasksThatHaveEndedLeaveNoBar() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS.map { it.copy(state = "ended") })))
        assertTrue(texts().none { "running" in it }, texts().toString())
        assertEquals(0, onAllNodesWithContentDescription("Show the activity").fetchSemanticsNodes().size)
    }

    @Test
    fun theTaskBarCountsAndListsOnlyWhatRuns() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS)))
        assertTrue(texts().any { it == "3 running" }, texts().toString())
        assertTrue(onNodeWithContentDescription("Show the activity").getUnclippedBoundsInRoot().height <= 44.dp)
        onNodeWithContentDescription("Show the activity").performClick()
        waitForIdle()
        val said = texts()
        assertTrue(said.indexOf("Finished") in 1..<said.indexOfFirst { "watch the release CI" in it }, said.toString())
    }

    // muffit's tasks are "worker"s: one opened a sheet waiting for output no worker has.
    @Test
    fun aWorkerOpensItsConversation() = runComposeUiTest {
        RecordingIo.sent.clear()
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoTasks(PANE_ID, listOf(Task("w1", "worker", title = "Scout the repo")))))
        onNodeWithContentDescription("Show the activity").performClick()
        waitForIdle()
        onNodeWithContentDescription("Open Scout the repo").performClick()
        waitForIdle()
        assertTrue(RecordingIo.sent.any { it is ClientMsg.ConvoSub && it.id == "w1" }, RecordingIo.sent.toString())
    }

    // Attaching on a source that takes no files is a press that cannot work.
    @Test
    fun theAttachButtonIsOfferedOnlyWhereTheSourceTakesFiles() {
        for ((abilities, offered) in listOf(SEAM_HEADLESS to true, MUFFIT to true, CODEX to false, TERMINAL to true)) {
            runComposeUiTest {
                seamView(PORTRAIT, seamPane(abilities = abilities))
                assertEquals(
                    if (offered) 1 else 0,
                    onAllNodesWithContentDescription("Attach a file", substring = true).fetchSemanticsNodes().size,
                    "$abilities",
                )
            }
        }
    }

    // Each was a bare text stretched to a finger's height, so its word stood at the top of the pill.
    @Test
    fun aButtonsWordIsInTheMiddleOfIt() = runComposeUiTest {
        val controls = listOf(
            Control("plan", "Plan", "toggle", JsonPrimitive(true)),
            Control("budget", "Budget", "number", JsonPrimitive(4)),
        )
        val pane = seamPane(ServerMsg.ConvoControls(PANE_ID, controls))
        seamScreen(PORTRAIT) { SessionSheet(pane, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = SEAM_NOW) }
        for ((button, said) in listOf("Turn Plan off" to "on", "Change Budget" to "Change")) {
            val box = onNodeWithContentDescription(button).getUnclippedBoundsInRoot()
            val word = onNode(hasText(said) and hasAnyAncestor(hasContentDescription(button)), useUnmergedTree = true).getUnclippedBoundsInRoot()
            val off = (word.top + word.bottom) / 2 - (box.top + box.bottom) / 2
            assertTrue(off > (-1.5).dp && off < 1.5.dp, "$said is $off from the middle of its button")
        }
    }

    @Test
    fun aTroublesFixIsInTheMiddleOfItsButton() = runComposeUiTest {
        seamView(PORTRAIT, seamPane(ServerMsg.ConvoTrouble(PANE_ID, Trouble("auth", "Logged out", fix = TroubleFix.Login))))
        val box = onNodeWithContentDescription("Open the terminal").getUnclippedBoundsInRoot()
        val word = onNode(hasText("Open the terminal") and hasAnyAncestor(hasContentDescription("Open the terminal")), useUnmergedTree = true).getUnclippedBoundsInRoot()
        val off = (word.top + word.bottom) / 2 - (box.top + box.bottom) / 2
        assertTrue(off > (-1.5).dp && off < 1.5.dp, "$off")
    }

    // LANDSCAPE_TOUCH was used on a portrait phone: 36 dp where the rule says 44.
    @Test
    fun controlsAreFullSizeExceptOnARotatedPhone() {
        for ((size, least) in listOf(PORTRAIT to 44.dp, LANDSCAPE to 36.dp)) {
            runComposeUiTest {
                seamView(size, seamPane(ServerMsg.ConvoTasks(PANE_ID, SEAM_TASKS)))
                val fold = onNodeWithContentDescription("Show the activity").getUnclippedBoundsInRoot()
                assertTrue(fold.height >= least, "$size: ${fold.height}")
                if (least == 36.dp) assertTrue(fold.height < 44.dp, "landscape keeps its room: ${fold.height}")
            }
        }
    }
}
