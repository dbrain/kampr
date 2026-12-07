package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.HeldBytes
import dev.kampr.conversation.files.LocalHeldBytes
import dev.kampr.shared.model.ComposerMirror
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.PickedFile
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.EditKeys
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.ServerMsg
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val REPLY = "Reply to claude"
private const val OTHER_ID = "01JNODE.../w3:p5"
private const val BACK = "\u007f"
private val KEYS = EditKeys(back = BACK, left = "\u001b[D", right = "\u001b[C", newline = "\n", images = true)

private fun picked(name: String, mime: String? = "image/png") = PickedFile(name, mime, pngBytes(40, 30))

private fun path(name: String) = "/p/pastes/$name"

private fun pasteOf(name: String) = "\u001b[200~${path(name)}\u001b[201~"

private class GalleryNode : PaneIo {
    val sent = mutableListOf<ClientMsg>()
    override val readOnly = false
    override fun send(msg: ClientMsg) {
        sent += msg
    }
    override fun prefs(paneId: String): PanePrefs = PanePrefs()

    val typed get() = sent.filterIsInstance<ClientMsg.InputText>().map { it.text }
}

private class GalleryDesk {
    val store = KamprStore()
    val io = GalleryNode()
    val showing: MutableState<String?> = mutableStateOf(PANE_ID)
    val opened = mutableListOf<FilesPlace>()
    val pane get() = store.pane(PANE_ID)

    fun hear(text: String, caret: Int = text.length) = store.accept(ServerMsg.ConvoComposer(PANE_ID, text, "\u0003", caret, KEYS))

    fun attached(name: String, mime: String? = "image/png", text: String = "${path(name)} ", live: Boolean = false) {
        attach(pane, io, picked(name, mime), live)
        store.accept(ServerMsg.Pasted(PANE_ID, io.sent.filterIsInstance<ClientMsg.Paste>().last().id, path = path(name), text = text))
    }
}

@Composable
private fun GalleryScreen(desk: GalleryDesk) {
    CompositionLocalProvider(
        LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
        LocalConnectionStatus provides ConnectionStatus.Live("full"),
        LocalPaneIo provides desk.io,
        LocalHeldBytes provides HeldBytes(),
        LocalOpenPlace provides { place: FilesPlace -> desk.opened += place },
    ) {
        Box(Modifier.fillMaxSize()) {
            desk.showing.value?.let { ConversationView(desk.store.pane(it), demoInfo().copy(id = it), Modifier.fillMaxSize()) }
        }
    }
}

@OptIn(ExperimentalTestApi::class)
class ComposerGalleryTest {
    private fun gallery(body: ComposeUiTest.(GalleryDesk) -> Unit) = runComposeUiTest {
        val desk = GalleryDesk()
        setContent { GalleryScreen(desk) }
        body(desk)
    }

    private fun ComposeUiTest.act(what: () -> Unit) {
        runOnIdle(what)
        waitForIdle()
    }

    private fun ComposeUiTest.shown() = onNodeWithContentDescription(REPLY).fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    private fun ComposeUiTest.has(description: String) = onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty()

    private fun ComposeUiTest.left(description: String) = onNodeWithContentDescription(description).getBoundsInRoot().left

    private fun ComposeUiTest.backspace(times: Int = 1) {
        onNodeWithContentDescription(REPLY).requestFocus()
        onNodeWithContentDescription(REPLY).performKeyInput { repeat(times) { pressKey(Key.Backspace) } }
        waitForIdle()
    }

    private fun ComposeUiTest.send() {
        onNodeWithContentDescription("Send this reply to claude").performClick()
        waitForIdle()
    }

    // "alpha [Image #1]gamma" in a Claude pane's box, its picture attached here.
    private fun ComposeUiTest.placed(desk: GalleryDesk) {
        act { desk.hear("") }
        onNodeWithContentDescription(REPLY).performTextInput("alpha gamma")
        onNodeWithContentDescription(REPLY).performTextInputSelection(TextRange(6))
        waitForIdle()
        act { desk.attached("shot.png", text = pasteOf("shot.png"), live = true) }
        act { desk.hear("alpha [Image #1]gamma", 16) }
        waitUntil(timeoutMillis = 5_000) { desk.pane.draft == "alpha [Image #1]gamma" }
        waitForIdle()
    }

    @Test
    fun aFileIsATileAndTheWordsNameItByTheTagTheTileWears() = gallery { desk ->
        act { desk.attached("shot.png") }
        assertEquals("[image 1: shot.png] ", desk.pane.draft)
        assertEquals("[Image #1] ", shown())
        onNodeWithText("Reply to claude…").assertDoesNotExist()
        onNodeWithText("Image #1", useUnmergedTree = true).assertExists()
        val tile = onNodeWithContentDescription("Open shot.png").getBoundsInRoot()
        val field = onNodeWithContentDescription(REPLY).getBoundsInRoot()
        assertTrue(tile.bottom <= field.top, "the tile stands above the text")
        onNodeWithContentDescription("Remove shot.png").assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp)
        onNodeWithContentDescription(REPLY).performTextInput("look")
        waitForIdle()
        assertEquals("[Image #1] look", shown())
        assertEquals("[image 1: shot.png] look", desk.pane.draft)
        onNodeWithContentDescription("Open shot.png").performClick()
        assertEquals(1, desk.opened.size)
    }

    // A box built again for the file loses the keyboard, its undo and where its tiles were scrolled.
    @Test
    fun attachingLeavesTheReplyBoxFocused() {
        for (live in listOf(false, true)) {
            gallery { desk ->
                act { desk.hear("") }
                onNodeWithContentDescription(REPLY).requestFocus()
                act { attach(desk.pane, desk.io, picked("shot.png"), live) }
                onNodeWithContentDescription(REPLY).assertIsFocused()
                act { desk.store.accept(ServerMsg.Pasted(PANE_ID, desk.pane.files.all.single().id, path = path("shot.png"), text = pasteOf("shot.png"))) }
                onNodeWithContentDescription(REPLY).assertIsFocused()
            }
        }
    }

    @Test
    fun tilesStandInTheOrderTheReplyWillNameThem() = gallery { desk ->
        onNodeWithContentDescription(REPLY).performTextInput("before after")
        onNodeWithContentDescription(REPLY).performTextInputSelection(TextRange(6))
        waitForIdle()
        act { desk.attached("second.png") }
        onNodeWithContentDescription(REPLY).performTextInputSelection(TextRange(0))
        waitForIdle()
        act { desk.attached("first.txt", "text/plain") }
        assertEquals("[file 2: first.txt] before [image 1: second.png] after", desk.pane.draft)
        assertEquals("[File #2] before [Image #1] after", shown())
        onNodeWithText("File #2", useUnmergedTree = true).assertExists()
        assertTrue(left("Open first.txt") < left("Open second.png"))
        onNodeWithText("first.txt").assertExists()
        onNodeWithText("TXT").assertExists()

        send()
        assertEquals(listOf("/p/pastes/first.txt before /p/pastes/second.png after", "\r"), desk.io.typed)
        assertFalse(has("Open first.txt"))
        assertTrue(desk.pane.files.all.isEmpty())
    }

    @Test
    fun removingTheTileRemovesItsLabelAndRemovingTheLabelRemovesTheTile() {
        val ways = listOf<Pair<String, ComposeUiTest.() -> Unit>>(
            "the cross" to { onNodeWithContentDescription("Remove shot.png").performClick() },
            "backspace" to { backspace(7) },
            "the line cut back" to {
                onNodeWithContentDescription(REPLY).requestFocus()
                onNodeWithContentDescription(REPLY).performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.U) } }
            },
        )
        for ((what, remove) in ways) {
            gallery { desk ->
                act { desk.attached("shot.png") }
                onNodeWithContentDescription(REPLY).performTextInput("later")
                waitForIdle()
                remove()
                mainClock.advanceTimeBy(ComposerMirror.SYNC_AFTER)
                waitForIdle()
                assertEquals(if (what == "the cross") "later" else "", desk.pane.draft, what)
                assertFalse(has("Open shot.png"), what)
                assertTrue(desk.pane.files.all.isEmpty(), what)
            }
        }
    }

    @Test
    fun aRefusedFileIsAFailedTileWithTheReason() = gallery { desk ->
        act { attach(desk.pane, desk.io, picked("shot.png")) }
        assertTrue(has("Sending shot.png"))
        onNodeWithText("sending").assertExists()
        act { desk.store.accept(ServerMsg.Pasted(PANE_ID, desk.pane.files.all.single().id, refused = "no room")) }
        assertTrue(has("shot.png was refused"))
        onNodeWithText("failed").assertExists()
        onNodeWithText("shot.png: no room").assertExists()
        assertEquals("", desk.pane.draft)
    }

    // The words go before the frame that would take the tile with them.
    @Test
    fun theCrossOnATileWhoseTokenHasJustGoneDoesNothing() = gallery { desk ->
        placed(desk)
        val remove = onNodeWithContentDescription("Remove shot.png").fetchSemanticsNode().config[SemanticsActions.OnClick]
        mainClock.autoAdvance = false
        val field = onNodeWithContentDescription(REPLY).fetchSemanticsNode().config[SemanticsActions.SetText]
        runOnUiThread {
            assertEquals(true, field.action?.invoke(AnnotatedString("alpha gamma")))
            remove.action?.invoke()
        }
        mainClock.autoAdvance = true
        waitForIdle()
        assertEquals("alpha gamma", shown())
    }

    @Test
    fun aTokenThePaneDrewIsItsTileWhereThisClientHoldsThePicture() = gallery { desk ->
        placed(desk)
        assertEquals("alpha [Image #1]gamma", shown())
        onNodeWithText("Image #1", useUnmergedTree = true).assertExists()
        onNodeWithContentDescription("Open shot.png").assertExists()
        send()
        assertEquals(listOf("alpha gamma", "\u001b[D".repeat(5), "\r"), desk.io.typed)
        assertFalse(has("Open shot.png"))
    }

    @Test
    fun aTokenWhosePictureIsNotHeldHereStaysAsText() = gallery { desk ->
        placed(desk)
        act { desk.hear("alpha [Image #1]gamma [Image #2]") }
        waitUntil(timeoutMillis = 5_000) { desk.pane.draft.endsWith("[Image #2]") }
        assertEquals("alpha [Image #1]gamma [Image #2]", shown())
        assertEquals(1, onAllNodesWithContentDescription("Open shot.png").fetchSemanticsNodes().size)
    }

    @Test
    fun removingAPlacedTileTakesItsTokenOutOfThePaneAndTheOtherWayRound() {
        val ways = listOf<Pair<String, ComposeUiTest.() -> Unit>>(
            "the cross" to { onNodeWithContentDescription("Remove shot.png").performClick() },
            "backspace" to { backspace() },
        )
        for ((what, remove) in ways) {
            gallery { desk ->
                placed(desk)
                remove()
                mainClock.advanceTimeBy(ComposerMirror.SYNC_AFTER)
                waitForIdle()
                assertEquals("alpha gamma", desk.pane.draft, what)
                assertEquals(BACK, desk.io.typed.last(), what)
                assertFalse(has("Open shot.png"), what)
            }
        }
    }

    @Test
    fun theDeskTakingTheTokenOutTakesTheTile() = gallery { desk ->
        placed(desk)
        act { desk.hear("alpha gamma", 6) }
        waitUntil(timeoutMillis = 5_000) { desk.pane.draft == "alpha gamma" }
        waitForIdle()
        assertFalse(has("Open shot.png"))
        act { desk.hear("", 0) }
        waitUntil(timeoutMillis = 5_000) { desk.pane.draft == "" }
        waitForIdle()
        assertTrue(desk.pane.files.all.isEmpty(), "an emptied line lets go of its pictures")
    }

    @Test
    fun tilesAreStillThereAfterTheTerminalOrAnotherPane() {
        for (away in listOf(null, OTHER_ID)) {
            for (mirrored in listOf(false, true)) {
                gallery { desk ->
                    if (mirrored) placed(desk) else act { desk.attached("shot.png") }
                    val draft = desk.pane.draft
                    act { desk.showing.value = away }
                    assertFalse(has("Open shot.png"), "$away")
                    act { desk.showing.value = PANE_ID }
                    assertEquals(draft, desk.pane.draft)
                    assertEquals(if (mirrored) "alpha [Image #1]gamma" else "[Image #1] ", shown())
                    onNodeWithContentDescription("Open shot.png").assertExists()
                }
            }
        }
    }

    @Test
    fun aQueuedMessageTakenBackBringsItsTiles() = gallery { desk ->
        act {
            desk.store.accept(ServerMsg.ConvoAbilities(PANE_ID, Abilities(input = listOf("unqueue", "files"))))
            desk.store.accept(ServerMsg.ConvoState(PANE_ID, "running"))
            desk.attached("shot.png", text = pasteOf("shot.png"))
        }
        onNodeWithContentDescription(REPLY).performTextInput("look")
        onNodeWithContentDescription("Send this reply", substring = true).performClick()
        waitForIdle()
        val first = desk.io.sent.filterIsInstance<ClientMsg.InputText>().single()
        assertEquals("${pasteOf("shot.png")} look", first.text)
        assertFalse(has("Open shot.png"))

        act {
            withdraw(desk.pane, desk.io, desk.pane.sends.all.single())
            desk.store.accept(ServerMsg.ConvoInput(PANE_ID, requireNotNull(first.id), "withdrawn"))
        }
        assertEquals("[image 1: shot.png] look", desk.pane.draft)
        assertEquals("[Image #1] look", shown())
        onNodeWithContentDescription("Open shot.png").assertExists()
        onNodeWithContentDescription("Send this reply", substring = true).performClick()
        waitForIdle()
        assertEquals(first.text, desk.io.typed.last())
    }

    @Test
    fun claudesQueueTakenBackBringsItsTiles() = gallery { desk ->
        act { desk.store.accept(ServerMsg.ConvoAbilities(PANE_ID, Abilities())) }
        placed(desk)
        send()
        act {
            desk.store.accept(ServerMsg.ConvoFacets(PANE_ID, Facets(queued = listOf(Queued("alpha [Image #1]gamma")))))
            desk.hear("", 0)
        }
        Thread.sleep(1_500)
        mainClock.advanceTimeBy(1_000)
        waitForIdle()
        act { recall(desk.pane, desk.io, 1e12) }
        act { desk.hear("alpha [Image #1]gamma", 21) }
        waitUntil(timeoutMillis = 5_000) { desk.pane.draft == "alpha [Image #1]gamma" }
        waitForIdle()
        assertEquals("alpha [Image #1]gamma", shown())
        onNodeWithContentDescription("Open shot.png").assertExists()
    }

    @Test
    fun tilesThatDoNotFitAreCountedAndReached() = gallery { desk ->
        act { desk.attached("shot0.png") }
        act { for (n in 1..15) desk.attached("shot$n.png") }
        mainClock.advanceTimeBy(2_000)
        waitForIdle()
        onNodeWithContentDescription("16 files, show the first").performClick()
        waitForIdle()
        mainClock.advanceTimeBy(2_000)
        waitForIdle()
        onNodeWithContentDescription("Open shot0.png").assertExists()
        onNodeWithContentDescription("16 files, show the last").performClick()
        waitForIdle()
        mainClock.advanceTimeBy(2_000)
        waitForIdle()
        onNodeWithContentDescription("Open shot15.png").assertExists()
    }
}
