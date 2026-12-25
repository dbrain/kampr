package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val QUOTED =
    "Herdr's `truncated` means there was more than you asked for.\nA short read can be truncated too."

private val QUOTING = Turn(
    "a-1",
    "assistant",
    "2026-08-24T09:00:06.000Z",
    listOf(Block.Md("It says so outright:\n\n> " + QUOTED.replace("\n", "\n> ") + "\n")),
)

private const val OPENING = "The off-by-one is in `window`: it uses min where max was meant."
private const val CLOSING = "Fixed, and the test that caught it:\n\n```kotlin\nassertEquals(3, window(4))\n```"
private const val SIGNING_OFF = "Both suites are green."
private const val COPY_REPLY = "Copy the last message of the reply of"
private const val COPY_PINNED = "Copy the last message of the reply you are inside"

private val ASKING = Turn("u-1", "user", "2026-08-24T09:00:00.000Z", listOf(Block.Md("why is the window short?")))

private fun calling(id: String) = Turn(
    id,
    "assistant",
    "2026-08-24T09:00:03.000Z",
    listOf(Block.Tool("Bash", "run the tests", 1, null), Block.Code(null, "1 passed", TOOL_OUTPUT)),
)

private fun saying(id: String, vararg text: String) = Turn(id, "assistant", "2026-08-24T09:00:04.000Z", text.map { Block.Md(it) })

// The last thing said is not the last step: an agent that answers and then runs one more check
// ends its reply on a call, and the answer is still the message above it.
private val ANSWERING = arrayOf(
    ASKING,
    saying("a-1", OPENING),
    calling("a-2"),
    saying("a-3", CLOSING, SIGNING_OFF),
    calling("a-4"),
)

private val LONG_ANSWERING = arrayOf(
    ASKING,
    saying("a-1", (1..60).joinToString("\n\n") { "Line $it of the working, long enough to hold the column." }),
    calling("a-2"),
    saying("a-3", CLOSING),
)

private fun paneOf(vararg turns: Turn): PaneState {
    val store = KamprStore()
    store.accept(ServerMsg.Convo(pane = PANE_ID, cursor = "q", more = false, turns = turns.toList()))
    return store.pane(PANE_ID)
}

@Composable
private fun Screen(board: HeldClipboard, pane: PaneState) {
    CompositionLocalProvider(
        LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone),
        LocalPaneIo provides RecordingIo,
        LocalClipboard provides board,
    ) {
        Box(Modifier.size(PORTRAIT.first, PORTRAIT.second)) {
            ConversationView(pane, demoInfo(), Modifier.fillMaxSize())
        }
    }
}

private const val TABLE = """Here:

| crate | what it **does** | tests |
|:--|---|--:|
| `core` | [wire](https://kampr.dev) ✅ | 203 |
| tui | 日本 | 9 |
"""

private const val LONG_CELL = "the pane reads the outer box rather than the layout rect because the column it keeps back belongs to the scrollbar and not to the text"

@OptIn(ExperimentalTestApi::class)
class CopyTest {
    private fun copiedTable(markdown: String): String? {
        val board = HeldClipboard()
        runComposeUiTest {
            setContent { Screen(board, paneOf(ASKING, saying("a-1", markdown))) }
            onNodeWithContentDescription("Copy the table").performClick()
            waitForIdle()
            onNodeWithContentDescription("Copied").assertIsDisplayed()
        }
        return board.held
    }

    // A chat app draws no markdown table and its prose face lines nothing up, so what is pasted is
    // a code block already padded, with the words as they were read.
    @Test
    fun a_table_is_copied_as_a_code_block_that_keeps_its_columns() {
        val expected = """
            ```
            | crate | what it does | tests |
            |-------|--------------|-------|
            | core  | wire ✅      |   203 |
            | tui   | 日本         |     9 |
            ```
        """.trimIndent()
        assertEquals(expected, copiedTable(TABLE))
    }

    @Test
    fun a_table_too_wide_for_a_chat_wraps_inside_its_cells_and_rules_off_its_rows() {
        val copied = copiedTable("| theme | what |\n|---|---|\n| soft | $LONG_CELL |\n| hard | short |").orEmpty()
        val lines = copied.lines().drop(1).dropLast(1)
        assertEquals(1, lines.map { it.length }.distinct().size, copied)
        assertTrue(lines.first().length <= 90, copied)
        assertEquals(LONG_CELL, lines.drop(2).takeWhile { !it.startsWith("|-") }.joinToString(" ") { it.split('|')[2].trim() })
        assertEquals(2, lines.count { it.startsWith("|-") }, copied)
    }

    // A quote is the one block a reader wants out of the transcript verbatim and cannot select
    // cleanly on a phone. What comes off the button is what was quoted: no `> ` down the left, and
    // the line breaks the writer wrote rather than the ones the paragraph was laid out with.
    @Test
    fun copying_a_quote_yields_the_words_without_the_markers_that_marked_them() = runComposeUiTest {
        val board = HeldClipboard()
        setContent { Screen(board, paneOf(QUOTING)) }
        onNodeWithContentDescription("Copy the quote").performClick()
        waitForIdle()
        assertEquals(QUOTED, board.held)
        onNodeWithContentDescription("Copied").assertIsDisplayed()
    }

    @Test
    fun a_patch_is_copied_as_the_agent_wrote_it() = runComposeUiTest {
        val patch = "@@ -1 +1 @@\n-old\n+new"
        val board = HeldClipboard()
        setContent { Screen(board, paneOf(ASKING, Turn("a-1", "assistant", null, listOf(Block.Diff("src/a.rs", patch))))) }
        onNodeWithContentDescription("Copy the patch").performClick()
        waitForIdle()
        assertEquals(patch, board.held)
    }

    // A message long enough to be put away is long enough to be worth taking whole.
    @Test
    fun a_long_message_of_yours_is_copied_as_it_was_typed() = runComposeUiTest {
        val typed = (1..12).joinToString("\n") { "- point $it" }
        val board = HeldClipboard()
        setContent { Screen(board, paneOf(ASKING.copy(blocks = listOf(Block.Md(typed))))) }
        onNodeWithContentDescription("Copy the message").performClick()
        waitForIdle()
        assertEquals(typed, board.held)
    }

    // What a reader copying "the answer" wants is the message the reply ended on, as the markdown
    // it was written in — not the notes the agent left on its way there, and not its tool output.
    @Test
    fun copying_a_reply_yields_the_last_thing_it_said_and_nothing_before_it() = runComposeUiTest {
        val board = HeldClipboard()
        setContent { Screen(board, paneOf(*ANSWERING)) }
        onNodeWithContentDescription(COPY_REPLY, substring = true).performClick()
        waitForIdle()
        assertEquals("$CLOSING\n\n$SIGNING_OFF", board.held)
        onNodeWithContentDescription("Copied").assertIsDisplayed()
    }

    @Test
    fun a_reply_that_said_nothing_offers_nothing_to_copy() = runComposeUiTest {
        setContent { Screen(HeldClipboard(), paneOf(ASKING, calling("a-1"))) }
        onNodeWithContentDescription("Put away the reply of", substring = true).assertExists()
        onNodeWithContentDescription(COPY_REPLY, substring = true).assertDoesNotExist()
        onNodeWithContentDescription(COPY_PINNED, substring = true).assertDoesNotExist()
    }

    // The reader finishes a long answer at its end, where its own head is a screen or more above
    // them; the bar pinned in its place is where the copy has to be.
    @Test
    fun a_long_reply_is_copied_from_the_bar_pinned_where_the_reader_is() = runComposeUiTest {
        val board = HeldClipboard()
        setContent { Screen(board, paneOf(*LONG_ANSWERING)) }
        waitForIdle()
        onNodeWithText("assertEquals(3, window(4))", substring = true).assertIsDisplayed()
        onNodeWithContentDescription(COPY_PINNED, substring = true).assertIsDisplayed().performClick()
        waitForIdle()
        assertEquals(CLOSING, board.held)
    }
}
