package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.elapsedSpan
import dev.kampr.shared.util.parseIsoMillis

// What a reply says about itself in one line: how much of it there is, and — put away — the first
// thing it said. "Steps" rather than "turns", because a turn is the transcript's word for a record
// and a step is what the reader watched happen.
fun replyTally(reply: Reply): String {
    val steps = if (reply.steps == 1) "1 step" else "${reply.steps} steps"
    val calls = if (reply.tools == 1) "1 call" else "${reply.tools} calls"
    return if (reply.tools == 0) steps else "$steps · $calls"
}

fun replyLabel(agent: String?, stamp: String?, reply: Reply, collapsed: Boolean): String = listOfNotNull(
    agent ?: "agent",
    stamp,
    replyTally(reply),
    replyGist(reply).takeIf { collapsed && it.isNotEmpty() },
).joinToString(", ")

// The head of one reply, and the control that puts the whole thing away. This is the row a reader
// reaches for: what they want gone is an answer and its thirty tool calls, not one of the thirty,
// and until this existed the only way to clear a long reply off the screen was to scroll past it.
@Composable
fun ReplyHead(
    reply: Reply,
    agent: String?,
    now: Double,
    collapsed: Boolean,
    onToggle: () -> Unit,
    edge: BlockEdge,
    modifier: Modifier = Modifier,
    working: Boolean = false,
) {
    val tokens = Kampr.tokens
    val skin = speakerSkin(Speaker.Agent, agent)
    val stamp = replySpan(reply.at, reply.until, now)
    val held = replyLabel(agent, stamp, reply, collapsed)
    val last = lastMessage(reply)
    val spent = if (working) null else workedFor(reply)
    val headline = when {
        working -> "Working"
        spent != null -> "Worked for $spent"
        reply.tools > 0 -> replyTally(reply)
        else -> skin.label
    }
    BlockFrame(skin, edge, modifier) {
        DisableSelection {
            Column {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Row(
                        Modifier
                            .weight(1f)
                            .touchable(LANDSCAPE_TOUCH)
                            .action(
                                if (collapsed) "Show the reply of $held" else "Put away the reply of $held",
                                onToggle,
                                selected = !collapsed,
                            ),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(7.dp),
                    ) {
                        KText(headline, tokens.type.caption, tokens.color.dim)
                        IconGlyph(
                            if (collapsed) KamprIcons.chevronRight else ConversationIcons.chevronDown,
                            11.dp,
                            tokens.color.mute,
                        )
                        Box(Modifier.weight(1f))
                        if (stamp != null) KText(stamp, tokens.type.micro, tokens.color.mute)
                    }
                    if (last.isNotEmpty()) CopyGlyph(last, "last message of the reply of $held", Modifier.offset(x = 12.dp))
                }
                Box(Modifier.padding(bottom = 4.dp).fillMaxWidth().height(1.dp).background(tokens.color.line))
                if (collapsed) {
                    KText(replyGist(reply), tokens.type.caption, tokens.color.dim, Modifier.padding(top = 8.dp), maxLines = 1)
                }
            }
        }
    }
}

// From the first record to the last, where the harness dates them: muffit does not.
fun workedFor(reply: Reply): String? {
    val from = parseIsoMillis(reply.at) ?: return null
    val to = parseIsoMillis(reply.until) ?: return null
    return if (to - from < 1000) null else elapsedSpan(to - from)
}
