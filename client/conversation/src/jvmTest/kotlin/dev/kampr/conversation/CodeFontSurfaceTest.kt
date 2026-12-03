package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.FilesHost
import dev.kampr.conversation.files.NumberedLines
import dev.kampr.conversation.files.SideBySideDiff
import dev.kampr.conversation.files.Stack
import dev.kampr.conversation.files.TextStream
import dev.kampr.conversation.files.UnifiedDiff
import dev.kampr.conversation.md.Markdown
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.AS_TYPED
import dev.kampr.shared.theme.FamilyId
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.Turn
import java.io.File
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val REPO = "/home/u/demo"
private const val PATCH = "diff --git a/n.kt b/n.kt\n--- a/n.kt\n+++ b/n.kt\n@@ -118,2 +118,2 @@\n ctx => 1\n-old != 2\n+new >= 3\n"
private const val COMMIT = "commit 8a50ea5\nAuthor: Danny <d@x>\n\n    the subject\n\n$PATCH"
private val SHELL = Task("s1", "shell", call = "npm run dev", since = "2026-11-27T10:12:00Z")

private fun paneWith(vararg frames: ServerMsg) = KamprStore().also { for (frame in frames) it.accept(frame) }.pane(PANE_ID)

private object CommitIo : PaneIo by RecordingIo {
    override suspend fun attachment(paneId: String, id: String): AttachmentBytes = if (id == commitAttachmentId(REPO, "8a50ea5")) {
        AttachmentBytes.Ok(COMMIT.encodeToByteArray(), "text/plain")
    } else {
        AttachmentBytes.Failed("no such attachment")
    }
}

private val LINES = TextStream.whole("val q = 1".encodeToByteArray(), null)
private val COMMIT_PLACE = FilesPlace.Commit("01JNODE", PANE_ID, REPO, "8a50ea5")

private val CHAT = paneWith(
    ServerMsg.Convo(
        pane = PANE_ID,
        cursor = "t2",
        more = false,
        turns = listOf(
            Turn("t1", "user", "2026-08-20T09:00:01Z", listOf(Block.Md("make `pick(n) => str` total"))),
            Turn(
                "t2",
                "assistant",
                "2026-08-20T09:00:22Z",
                listOf(
                    Block.Md("The arm `0 => a` hid `n != 0`, and **`bold`** or *`italic`* code reads the same. `├─ ∅`\n\n```rust\n// 0O 1lI {}[]\nfn pick(n: u8) -> &str {\n    if n != 0 { \"some\" } else { \"none\" }\n}\n```"),
                    Block.Diff("src/pick.rs", "@@ -1,3 +1,3 @@\n match n {\n-    0 => a == b,\n+    _ => a >= b,\n }"),
                ),
            ),
        ),
    ),
)

private val TASK_PANE = paneWith(
    ServerMsg.ConvoTasks(PANE_ID, listOf(SHELL)),
    ServerMsg.ConvoTask(PANE_ID, SHELL.id, 0, "listening on 3000"),
)

private class Surface(val name: String, vararg val code: String, val draw: @Composable () -> Unit)

private val SURFACES = listOf(
    Surface("code block", "let a = 1") { CodeCard("rs", "let a = 1", "") },
    Surface("diff card", "+new >= 3", "n.kt") { DiffCard("src/n.kt", PATCH, "") },
    Surface("unified diff", "+new >= 3") { UnifiedDiff(PATCH, Modifier.fillMaxSize()) },
    Surface("side by side diff", "old != 2", "119") { SideBySideDiff(PATCH, Modifier.fillMaxSize()) },
    Surface("file view", "val q = 1", "1") { NumberedLines(LINES, "kt") },
    Surface("tool summary and output", "cargo test -q", "3 passed") {
        ToolCard(
            tool = Block.Tool("Bash", "cargo test -q", 1, "done"),
            detail = emptyList(),
            query = "",
            expanded = true,
            onToggle = {},
            modifier = Modifier.fillMaxWidth(),
            output = Block.Code(null, "3 passed", TOOL_OUTPUT),
        )
    },
    Surface("pending context", "rm -rf build") { PendingContext("rm -rf build") },
    Surface("commit", "    the subject", "n.kt", "+new >= 3") { FilesHost(COMMIT_PLACE, Stack(COMMIT_PLACE), Modifier.fillMaxSize()) },
    Surface("task output", "npm run dev", "listening on 3000") {
        Column(Modifier.fillMaxSize()) { TaskOutputSheet(TASK_PANE, SHELL, RecordingIo, Breakpoint.Portrait, onDismiss = {}, now = 0.0) }
    },
    Surface("task row", "npm run dev") { TaskRow(SHELL, listOf(SHELL), 0.0, null) },
    Surface("folded task bar", "· npm run dev") {
        ActivityLine(TASK_PANE, {}, open = false, onFold = {}, now = 0.0)
    },
)

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.laid(text: String): List<TextLayoutResult> {
    waitUntilAtLeastOneExists(hasText(text, substring = true), 5_000)
    return onAllNodesWithText(text, substring = true, useUnmergedTree = true).fetchSemanticsNodes().mapNotNull { node ->
        val into = mutableListOf<TextLayoutResult>()
        val _ = node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(into)
        into.singleOrNull()
    }
}

@OptIn(ExperimentalTestApi::class)
class CodeFontSurfaceTest {
    private val plex = tokensFor(SoftTheme, TypeScale.Phone)
    private val jetbrains = tokensFor(SoftTheme, TypeScale.Phone, code = FamilyId.JetBrainsMono)

    @Composable
    private fun On(tokens: KamprTokens, content: @Composable () -> Unit) {
        CompositionLocalProvider(LocalTokens provides tokens, LocalPaneIo provides CommitIo, LocalReduceMotion provides true) {
            Box(Modifier.size(PORTRAIT.first, PORTRAIT.second)) { content() }
        }
    }

    @Test
    fun everyCodeSurfaceIsDrawnInTheCodeFaceAndRedrawnWhenItChanges() {
        val complaints = SURFACES.flatMap { surface ->
            val found = mutableListOf<String>()
            runComposeUiTest {
                var tokens by mutableStateOf(plex)
                setContent { On(tokens, surface.draw) }
                for (next in listOf(plex, jetbrains, plex)) {
                    tokens = next
                    waitForIdle()
                    for (text in surface.code) {
                        val styles = laid(text).map { it.layoutInput.style }
                        if (styles.none { it.fontFamily == next.fonts.code }) {
                            found += "${surface.name}: '$text' is in ${styles.map { it.fontFamily }}"
                        }
                    }
                }
            }
            found
        }
        assertTrue(complaints.isEmpty(), complaints.joinToString("\n"))
    }

    @Test
    fun inlineCodeInASentenceAndInATableIsInTheCodeFaceAndTheSentenceIsNot() = runComposeUiTest {
        setContent { On(jetbrains) { Column { Markdown("see `a => b` there\n\n| head |\n|---|\n| cell `c != d` |\n", "") } } }
        for ((sentence, code) in listOf("see " to "a => b", "cell " to "c != d")) {
            val input = laid(sentence).first().layoutInput
            assertEquals(jetbrains.fonts.ui, input.style.fontFamily)
            val spans = input.text.spanStyles.filter { it.item.fontFamily == jetbrains.fonts.code }
            assertEquals(listOf(code), spans.map { input.text.text.substring(it.start, it.end) })
            assertEquals(null, spans.single().item.fontFeatureSettings)
        }
    }

    @Test
    fun codeIsReadWithItsLigaturesAndADiffAsItWasTyped() {
        val drawn = SURFACES.associate { surface ->
            var features = emptySet<String?>()
            runComposeUiTest {
                setContent { On(jetbrains, surface.draw) }
                features = laid(surface.code.first()).map { it.layoutInput.style.fontFeatureSettings }.toSet()
            }
            surface.name to features
        }
        val diffs = setOf("diff card", "unified diff", "side by side diff")
        for ((name, features) in drawn) {
            val want = if (name in diffs) AS_TYPED else null
            assertTrue(want in features && features.all { it == null || it == want }, "$name is drawn with $features")
        }
    }

    @Test
    fun labelsAndProseKeepTheThemesOwnFaces() = runComposeUiTest {
        setContent {
            On(jetbrains) {
                Column {
                    CodeCard("rs", "let a = 1", "")
                    TaskRow(Task("a1", "agent", title = "Explore the tree"), emptyList(), 0.0, null)
                    Markdown("just prose", "")
                }
            }
        }
        for (label in listOf("rs", "Explore the tree")) {
            assertEquals(jetbrains.fonts.mono, laid(label).first().layoutInput.style.fontFamily, label)
        }
        assertEquals(jetbrains.fonts.ui, laid("just prose").first().layoutInput.style.fontFamily)
        assertEquals(plex.type, jetbrains.type)
    }

    // Two faces of the same proportions would hide a width that was never measured again, so the
    // change is to a face of other proportions entirely.
    @Test
    fun theGuttersAreMeasuredAgainWhenTheFaceChanges() = runComposeUiTest {
        val wide = tokensFor(SoftTheme, TypeScale.Phone, code = FamilyId.Archivo)
        var tokens by mutableStateOf(plex)
        setContent {
            CompositionLocalProvider(LocalDensity provides Density(4f)) {
                On(tokens) {
                    Column {
                        Box(Modifier.height(90.dp)) { NumberedLines(LINES, "kt") }
                        Box(Modifier.height(90.dp)) { SideBySideDiff(PATCH) }
                    }
                }
            }
        }
        fun edges() = listOf("val q = 1", "old != 2").map { text ->
            waitForIdle()
            onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().first().boundsInRoot.left
        }
        val first = edges()
        tokens = wide
        val second = edges()
        assertTrue(first.zip(second).all { (a, b) -> a != b }, "$first then $second")
        tokens = plex
        assertEquals(first, edges())
    }

    @Test
    fun anOpenConversationIsRedrawnInPlaceInTheFacePickedUnderIt() = runComposeUiTest {
        var tokens by mutableStateOf(plex)
        setContent {
            On(tokens) { ConversationView(CHAT, demoInfo(status = "idle"), Modifier.fillMaxSize()) }
        }
        fun shot(): IntArray {
            waitForIdle()
            return onRoot().captureToImage().toPixelMap().buffer.copyOf()
        }
        val first = shot()
        tokens = jetbrains
        assertFalse(first.contentEquals(shot()), "nothing was redrawn")
        tokens = tokensFor(SoftTheme, TypeScale.Phone, code = FamilyId.IbmPlexMono)
        assertContentEquals(first, shot(), "Plex picked over a Plex theme is the same picture")
    }

    @Test
    fun theConversationRendersInEachFace() {
        for ((name, tokens) in mapOf("ibm-plex-mono" to plex, "jetbrains-mono" to jetbrains)) {
            for ((scale, width) in listOf("phone" to PORTRAIT.first, "desktop" to 900.dp)) {
                renderArtboard(width, 620.dp, SoftTheme, TypeScale.Phone, File("build/artboards/code-font-$name-$scale.png")) {
                    CompositionLocalProvider(LocalTokens provides tokens) {
                        ConversationView(CHAT, demoInfo(status = "idle"), Modifier.fillMaxSize())
                    }
                }
            }
        }
    }
}
