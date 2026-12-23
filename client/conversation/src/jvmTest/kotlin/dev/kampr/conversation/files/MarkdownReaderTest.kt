package dev.kampr.conversation.files

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import dev.kampr.conversation.DESKTOP
import dev.kampr.conversation.PORTRAIT
import dev.kampr.conversation.aLink
import dev.kampr.conversation.tokensFor
import dev.kampr.shared.net.fileAttachmentId
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.filePlace
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val PANE = "01JNODE/w3:p2"
private const val INDEX = "/home/u/demo/docs/index.md"
private val LONG_LINE = "A line of prose long enough to reach across any window it is given. ".repeat(12).trim()

@OptIn(ExperimentalTestApi::class)
class MarkdownReaderTest {
    private val left = mutableListOf<String>()

    private fun ComposeUiTest.read(markdown: String, size: Pair<Dp, Dp> = PORTRAIT): Stack {
        val nav = Stack(filePlace(PANE, INDEX))
        val browser = object : UriHandler {
            override fun openUri(uri: String) {
                left += uri
            }
        }
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
                LocalPaneIo provides FileNode(mapOf(fileAttachmentId(INDEX) to text(markdown))),
                LocalUriHandler provides browser,
                LocalOpenPlace provides { nav.open(it) },
            ) {
                Box(Modifier.size(size.first, size.second)) { FilesHost(nav.places.last(), nav, Modifier.fillMaxSize()) }
            }
        }
        waitUntilAtLeastOneExists(hasText(markdown.lines().first().trimStart('#', ' ').take(4), substring = true), 5_000)
        return nav
    }

    @Test
    fun aLinkToAnotherFileOpensItBesideTheOneBeingRead() {
        val cases = listOf(
            "Next: [setup](setup.md)" to "/home/u/demo/docs/setup.md",
            "Next: [setup](./guide/setup.md#install)" to "/home/u/demo/docs/guide/setup.md",
            "Next: [home](../README.md \"the readme\")" to "/home/u/demo/README.md",
            "Next: [notes](<my notes.md>)" to "/home/u/demo/docs/my notes.md",
            "Next: [notes](my%20notes.md)" to "/home/u/demo/docs/my notes.md",
            "Next: [licence](../LICENSE)" to "/home/u/demo/LICENSE",
            "Next: [code](../src/main.rs:42)" to "/home/u/demo/src/main.rs",
            "Next: [hosts](/etc/hosts)" to "/etc/hosts",
            "Next: see ./setup.md" to "/home/u/demo/docs/setup.md",
        )
        for ((markdown, path) in cases) {
            runComposeUiTest {
                val nav = read(markdown)
                onNode(aLink()).performClick()
                waitForIdle()
                assertEquals(path, (nav.places.last() as FilesPlace.File).path, markdown)
                assertEquals(2, nav.places.size, "back does not return to the file with the link")
            }
        }
        assertEquals(emptyList(), left)
    }

    @Test
    fun aWebLinkStillLeavesForTheBrowser() = runComposeUiTest {
        val nav = read("Next: [site](https://kampr.dev/docs)")
        onNode(aLink()).performClick()
        assertEquals(listOf("https://kampr.dev/docs"), left)
        assertEquals(1, nav.places.size)
    }

    @Test
    fun aLinkToASectionScrollsToIt() = runComposeUiTest {
        val nav = read("Jump to [it](#the-last--part)\n\n" + "filler\n\n".repeat(80) + "## The Last & Part\n\nfound")
        onNodeWithText("The Last & Part").assertIsNotDisplayed()
        onNode(aLink()).performClick()
        waitForIdle()
        onNodeWithText("The Last & Part").assertIsDisplayed()
        assertEquals(1, nav.places.size)
        assertEquals(emptyList(), left)
    }

    @Test
    fun onADesktopProseIsAReadableColumnUntilItIsAskedToFillTheWindow() = runComposeUiTest {
        read(LONG_LINE, DESKTOP)
        fun prose() = onNodeWithText(LONG_LINE).getUnclippedBoundsInRoot()
        assertTrue(prose().width <= 720.dp, "a line is ${prose().width} long")
        val margins = prose().left to onRoot().getUnclippedBoundsInRoot().right - prose().right
        assertTrue((margins.first - margins.second).value in -1f..1f, "off centre: $margins")

        onNodeWithContentDescription("Full width").performClick()
        waitForIdle()
        assertTrue(prose().width > 950.dp, "full width is ${prose().width}")
        onNodeWithContentDescription("Narrow width").performClick()
        waitForIdle()
        assertTrue(prose().width <= 720.dp)
    }

    @Test
    fun aPhoneHasNoWidthToChoose() = runComposeUiTest {
        read(LONG_LINE)
        assertEquals(0, onAllNodesWithContentDescription("Full width").fetchSemanticsNodes().size)
        assertTrue(onNodeWithText(LONG_LINE).getUnclippedBoundsInRoot().width > 350.dp)
    }
}
