package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SkikoComposeUiTest
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runSkikoComposeUiTest
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Looking
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.themeOf
import dev.kampr.shared.ui.CHANGES_EVERY_MS
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalLooking
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PANE_LINE
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.PaneScreenDesktop
import dev.kampr.shared.ui.PaneScreenMobile
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.PanePrefs
import kotlinx.coroutines.CompletableDeferred
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

private const val PANE_ID = "01JNODE/w1:p1"
private const val CWD = "/home/dbrain/dev/kampr/client"
private const val ROOT = "/home/dbrain/dev/kampr"
private const val CHANGED = """{"path":"a","abs":"$ROOT/a","staged":" ","unstaged":"M"}"""

private fun summary(added: Long?, removed: Long?, changes: String = CHANGED) = AttachmentBytes.Ok(
    """{"root":"$ROOT","changes":[$changes]${added?.let { ""","added":$it""" }.orEmpty()}${removed?.let { ""","removed":$it""" }.orEmpty()}}""".encodeToByteArray(),
    "application/json",
)

private class Repo(var answer: AttachmentBytes = summary(2233, 354), override val readOnly: Boolean = false) : PaneIo {
    val asked = mutableListOf<Pair<String, String>>()
    var hold: CompletableDeferred<Unit>? = null
    var atOnce = 0
    var most = 0

    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String) = PanePrefs()
    override suspend fun attachment(paneId: String, id: String): AttachmentBytes {
        asked += paneId to id
        most = maxOf(most, ++atOnce)
        try {
            hold?.await()
        } finally {
            atOnce--
        }
        return answer
    }
}

private class Bar(val width: Dp, val height: Dp, val desktop: Boolean = false, val landscape: Boolean = false)

private val DESKTOP = Bar(1280.dp, 860.dp, desktop = true)
private val LANDSCAPE = Bar(914.dp, 411.dp, landscape = true)
private val TABLET = Bar(800.dp, 1280.dp)
private val PORTRAIT = Bar(411.dp, 914.dp)
private val CRAMPED = Bar(420.dp, 340.dp, landscape = true)

private class Stage(val bar: Bar, val io: Repo) {
    var status by mutableStateOf("idle")
    var looking by mutableStateOf(Looking())
    var covered by mutableStateOf(false)
    var stale by mutableStateOf(false)
    val opened = mutableListOf<FilesPlace>()

    @Composable
    fun Screen() {
        val info = PaneInfo(
            id = PANE_ID,
            nodeId = "01JNODE",
            workspace = "kampr",
            cwd = CWD,
            agent = "claude",
            agentStatus = status,
            cols = 94,
            rows = 40,
            hasConversation = true,
        )
        val pane = PaneState(PANE_ID, StyleTable()).also { it.stale = stale }
        CompositionLocalProvider(
            LocalManage provides AllowManage,
            LocalPaneIo provides io,
            LocalLooking provides looking,
            LocalCovered provides covered,
            LocalOpenPlace provides { opened += it },
        ) {
            if (bar.desktop) {
                PaneScreenDesktop(pane, info, PaneView.Terminal, BlankSurfaces, io.readOnly, onView = {}, modifier = Modifier.fillMaxSize())
            } else {
                PaneScreenMobile(pane, info, PaneView.Terminal, BlankSurfaces, bar.landscape, io.readOnly, onBack = {}, onView = {}, modifier = Modifier.fillMaxSize())
            }
        }
    }
}

@OptIn(ExperimentalTestApi::class)
private fun on(bar: Bar, io: Repo = Repo(), body: SkikoComposeUiTest.(Stage) -> Unit) {
    val stage = Stage(bar, io)
    runSkikoComposeUiTest(Size(bar.width.value, bar.height.value), Density(1f)) {
        mainClock.autoAdvance = false
        setContent { CompositionLocalProvider(LocalTokens provides phoneTokens()) { Box(Modifier.fillMaxSize()) { stage.Screen() } } }
        mainClock.advanceTimeBy(200)
        body(stage)
    }
}

@OptIn(ExperimentalTestApi::class)
private fun SkikoComposeUiTest.changes() = onNode(hasContentDescription("Review changes", substring = true))

// A line measures what it draws apart from drawing it, so there is a second one that is never placed.
@OptIn(ExperimentalTestApi::class)
private fun SkikoComposeUiTest.reads(text: String) = assertEquals(1, onAllNodes(hasText(text), useUnmergedTree = true).fetchSemanticsNodes().count { it.layoutInfo.isPlaced }, text)

@OptIn(ExperimentalTestApi::class)
private fun SkikoComposeUiTest.offered() = onAllNodes(hasContentDescription("Review changes", substring = true)).fetchSemanticsNodes().any { it.layoutInfo.isPlaced }

@OptIn(ExperimentalTestApi::class)
class ChangesLineTest {
    @Test
    fun aBarWithRoomCarriesTheCountsAndOneWithoutDoesNot() {
        val shown = listOf(DESKTOP, LANDSCAPE, TABLET, PORTRAIT, CRAMPED).map { bar ->
            var there = false
            on(bar) { there = offered() }
            there
        }
        assertEquals(listOf(true, true, true, false, false), shown)
    }

    @Test
    fun aWarningIsNeverPutAwayForThem() {
        fun warned(width: Int, io: Repo): Boolean {
            var there = false
            on(Bar(width.dp, 340.dp, landscape = true), io) { stage ->
                stage.stale = true
                mainClock.advanceTimeBy(200)
                there = onAllNodes(hasContentDescription("Stale —", substring = true)).fetchSemanticsNodes().any { it.layoutInfo.isPlaced }
            }
            return there
        }
        val widths = 360..760 step 40
        val without = widths.associateWith { warned(it, Repo(AttachmentBytes.Failed("no", missing = true))) }
        assertEquals(setOf(true, false), without.values.toSet())
        assertEquals(without, widths.associateWith { warned(it, Repo()) })
    }

    @Test
    fun anUprightPhoneDoesNotAskForWhatItWouldNotShow() = on(PORTRAIT) { assertEquals(emptyList(), it.io.asked) }

    @Test
    fun theyAreWrittenWithSeparatorsAndSaidInWords() = on(DESKTOP) {
        reads("+2,233")
        reads("−354")
        onNode(hasContentDescription("Review changes: 1 file, 2,233 added, 354 removed")).assertExists()
    }

    @Test
    fun aPressOpensTheReviewOfThePanesRepository() {
        for ((bar, height) in listOf(DESKTOP to PANE_LINE, LANDSCAPE to LANDSCAPE_TOUCH, TABLET to 40.dp)) {
            on(bar) {
                changes().assertHeightIsEqualTo(height).performClick()
                mainClock.advanceTimeBy(500)
                assertEquals(listOf<FilesPlace>(FilesPlace.Repo("01JNODE", PANE_ID, ROOT)), it.opened)
                assertEquals(PANE_ID to repoAttachmentId(CWD), it.io.asked.first())
            }
        }
    }

    @Test
    fun nothingIsOfferedWithNothingToReview() {
        val none = mapOf(
            "clean" to Repo(summary(0, 0, changes = "")),
            "no repository" to Repo(AttachmentBytes.Failed("no", missing = true)),
            "a node that does not count" to Repo(summary(null, null)),
            "read-only" to Repo(readOnly = true),
        )
        assertEquals(
            emptyList(),
            none.filter { (_, io) ->
                var there = false
                on(DESKTOP, io) { there = offered() }
                there
            }.keys.toList(),
        )
    }

    @Test
    fun aChangeWithNoLinesIsCountedInFiles() = on(DESKTOP, Repo(summary(0, 0))) { reads("1 file") }

    @Test
    fun theyFollowAWorkingAgentAndRestWithAnIdleOne() = on(DESKTOP) { stage ->
        fun after(ms: Long): Int {
            mainClock.advanceTimeBy(ms)
            return stage.io.asked.size
        }
        assertEquals(1, after(CHANGES_EVERY_MS * 10))
        stage.status = "working"
        assertEquals(2, after(1_000))
        stage.io.answer = summary(2300, 354)
        assertEquals(2, after(CHANGES_EVERY_MS / 2))
        assertEquals(3, after(CHANGES_EVERY_MS))
        reads("+2,300")
        stage.status = "done"
        assertEquals(4, after(1_000))
        assertEquals(4, after(CHANGES_EVERY_MS * 10))
    }

    @Test
    fun nobodyLookingAsksNothingAndComingBackAsksOnce() = on(DESKTOP) { stage ->
        stage.status = "working"
        mainClock.advanceTimeBy(1_000)
        for (away in listOf({ gone: Boolean -> stage.looking = stage.looking.turned(!gone) }, { gone: Boolean -> stage.covered = gone })) {
            away(true)
            mainClock.advanceTimeBy(1_000)
            val before = stage.io.asked.size
            mainClock.advanceTimeBy(CHANGES_EVERY_MS * 10)
            assertEquals(before, stage.io.asked.size)
            away(false)
            mainClock.advanceTimeBy(1_000)
            assertEquals(before + 1, stage.io.asked.size)
        }
    }

    @Test
    fun oneIsAskedAtATimeAndTheLastNumbersStandMeanwhile() = on(DESKTOP) { stage ->
        val slow = CompletableDeferred<Unit>()
        stage.io.hold = slow
        for (status in listOf("working", "blocked", "working", "done")) {
            stage.status = status
            mainClock.advanceTimeBy(CHANGES_EVERY_MS * 3)
        }
        assertEquals(2, stage.io.asked.size)
        reads("+2,233")
        stage.io.hold = null
        slow.complete(Unit)
        mainClock.advanceTimeBy(1_000)
        assertEquals(3, stage.io.asked.size, "what moved while it was asking is asked about once")
        assertEquals(1, stage.io.most)
    }

    @Test
    fun aDroppedAskKeepsTheLastNumbers() = on(DESKTOP) { stage ->
        stage.io.answer = AttachmentBytes.Failed("the network went")
        stage.status = "working"
        mainClock.advanceTimeBy(1_000)
        assertEquals(2, stage.io.asked.size)
        reads("+2,233")
    }

    @Test
    fun theLineRenders() {
        val boards = mapOf(
            "changes-desktop" to DESKTOP,
            "changes-landscape" to LANDSCAPE,
            "changes-tablet" to TABLET,
            "changes-portrait" to PORTRAIT,
        )
        for ((name, bar) in boards) {
            val stage = Stage(bar, Repo()).also { it.status = "working" }
            val scale = if (bar.desktop) TypeScale.Desk else TypeScale.Phone
            render(bar.width, bar.height, themeOf("soft"), scale, File("build/artboards/$name.png")) { stage.Screen() }
        }
    }
}
