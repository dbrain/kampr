package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.CountWords
import dev.kampr.shared.net.filePathOf
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LabelText
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.Block

const val TOOL_RUNNING = "running"
const val TOOL_ERROR = "error"

fun toolLabel(tool: Block.Tool, gap: String): String = tool.summary?.let { "${tool.name}$gap$it" } ?: tool.name

@Composable
fun ToolCard(
    tool: Block.Tool,
    detail: List<Block>,
    query: String,
    expanded: Boolean,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
    sub: Block.Sub? = null,
    attachments: AttachmentStore = rememberAttachmentStore(""),
    output: Block.Code? = null,
) {
    val tokens = Kampr.tokens
    val running = tool.state == TOOL_RUNNING
    val failed = tool.state == TOOL_ERROR
    val tone = when {
        running -> tokens.color.working
        failed -> tokens.color.blocked
        else -> tokens.color.dim
    }
    // #173: a label that has to be guessed is a failed label. The count is the size of what the
    // tool wrote **back** — the node measures it off the result — and for a Bash call the body
    // under the chevron is one line of command, so a card that said "13 lines" and opened on one
    // was reporting two different things in the same breath.
    val outcome = when {
        running -> "running"
        failed -> "failed"
        else -> tool.lines?.let(::outputWord) ?: "finished"
    }
    // What opening it shows, which is the result only where the node carried one.
    val opens = if (output != null) "the output of" else "what was sent to"
    val body = detail.isNotEmpty() || output != null
    val named = toolLabel(tool, ", ")
    val path = filePathOf(tool.summary)
    val link = fileLink(path, attachments)
    val tally = remember(detail) { diffTally(detail) }
    val launched = sub?.takeIf { LocalOpenSub.current != null }
    val fold = if (expanded) "Hide $opens $named, $outcome" else "Show $opens $named, $outcome"
    Column(modifier) {
        if (launched != null) {
            SubCard(launched, state = outcome) {
                if (running || failed) KText(outcome, tokens.type.captionSmall, tone, Modifier.padding(end = 8.dp))
                if (body) {
                    Box(
                        Modifier.size(LANDSCAPE_TOUCH).action(fold, onToggle, selected = expanded),
                        contentAlignment = Alignment.Center,
                    ) { FoldGlyph(expanded) }
                }
            }
        } else {
            ToolLine(
                if (body) {
                    Modifier.touchable(LANDSCAPE_TOUCH).action(fold, onToggle, selected = expanded)
                } else {
                    Modifier.touchable(LANDSCAPE_TOUCH).named("Tool $named, $outcome")
                },
            ) {
                ToolGlyph(toolKind(tool.name).icon, tone)
                KText(toolVerb(tool), tokens.type.caption, tokens.color.dim)
                tool.summary?.let { summary ->
                    KText(
                        if (path != null) fileName(path) else summary,
                        tokens.code(tokens.type.meta).copy(textDecoration = TextDecoration.Underline.takeIf { link != null }),
                        tokens.color.text,
                        Modifier
                            .weight(1f, fill = false)
                            .then(if (link != null) Modifier.action("Open ${fileName(path.orEmpty())}", link) else Modifier),
                        maxLines = if (path != null) 1 else 2,
                    )
                }
                tally?.let { CountWords(it, Kampr.tokens.type.meta) }
                if (running || failed) KText(outcome, tokens.type.captionSmall, tone)
                if (body) FoldGlyph(expanded)
            }
        }
        if (path != null && link == null) FileAffordance(path, attachments)
        if (expanded && body) {
            Column(
                Modifier.padding(start = 24.dp, top = 4.dp, bottom = 8.dp),
                verticalArrangement = Arrangement.spacedBy(9.dp),
            ) {
                // Named only where there are two things to tell apart. On a card carrying the
                // call and nothing else the header has already said so, and a label over the
                // only thing in the box is chrome.
                if (output != null && detail.isNotEmpty()) {
                    LabelText("sent", tokens.type.metaSmall, tokens.color.mute)
                }
                for (block in detail) {
                    when (block) {
                        is Block.Code -> {
                            CodeCard(block.lang, block.text, query)
                            MoreOf(block.cut)
                        }

                        is Block.Diff -> DiffCard(block.path, block.text, query, attachments = attachments, cut = block.cut)

                        else -> Unit
                    }
                }
                output?.let { ToolOutput(it, tool.lines, query, labelled = detail.isNotEmpty()) }
                if (!running && !failed) {
                    tool.lines?.let { KText(outputWord(it), tokens.type.micro, tokens.color.mute) }
                }
            }
        }
    }
}

// The tool's own result, and how much of it this is. The node caps what it carries and leaves the
// `tool` block's `lines` as the true total, so a body shorter than the count is a body that was
// cut — said the way the file viewer already says it rather than in a second wording.
@Composable
private fun ToolOutput(block: Block.Code, total: Int?, query: String, labelled: Boolean) {
    val tokens = Kampr.tokens
    if (labelled) LabelText("output", tokens.type.metaSmall, tokens.color.mute)
    CodeCard(block.lang, block.text, query)
    val shown = linesOf(block.text)
    if (total != null && total > shown) {
        KText(
            "showing the first $shown of $total lines",
            tokens.type.micro,
            tokens.color.mute,
            Modifier.announce("Showing the first $shown of $total lines"),
            maxLines = 2,
        )
    }
}

internal fun linesOf(text: String): Int = if (text.isEmpty()) 0 else text.trimEnd('\n').count { it == '\n' } + 1

private fun outputWord(lines: Int): String = when (lines) {
    0 -> "no output"
    1 -> "1 line of output"
    else -> "$lines lines of output"
}
