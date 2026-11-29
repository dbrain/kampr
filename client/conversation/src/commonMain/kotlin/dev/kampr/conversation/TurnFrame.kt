package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.ui.edge
import dev.kampr.shared.wire.Turn

// The third one is nobody: a compaction summary is filed under a user record and neither spoken
// nor typed, and calling it either of the other two is the lie this exists to stop. The fourth is
// a person again — whoever typed it — before the harness has started on it, and the last three are
// this client's own reply before the harness has been seen to take it at all.
enum class Speaker { You, Queued, Agent, Summary, Sending, Undelivered, Unseen }

fun speakerOf(turn: Turn): Speaker = when {
    isSummary(turn) -> Speaker.Summary
    isQueued(turn) -> Speaker.Queued
    turn.kind == SENDING -> Speaker.Sending
    turn.kind == UNDELIVERED -> Speaker.Undelivered
    turn.kind == UNSEEN -> Speaker.Unseen
    turn.role == "user" -> Speaker.You
    else -> Speaker.Agent
}

// Whether a person pressed the keys, which is the question CommonMark's soft break answers wrongly
// for half a transcript: an agent's newline is where its own wrapping ran out and must not become a
// break, and a person's is a break they typed. The summary is the one turn filed under a user
// record that nobody typed — the harness wrote it, as markdown, like any reply.
fun typedByHand(turn: Turn): Boolean = when (speakerOf(turn)) {
    Speaker.You, Speaker.Queued, Speaker.Sending, Speaker.Undelivered, Speaker.Unseen -> true
    Speaker.Agent, Speaker.Summary -> false
}

// What tells the two apart, and it has to survive four themes: `accent` and `working` are the same
// colour in Phosphor and in Warm, and `done` is `text` in Brutalist. So a person's words are a
// bubble on the right and the agent's are the page itself, which no palette can flatten.
@Immutable
class SpeakerSkin(val tone: Color, val label: String, val bubble: Boolean = true, val mark: Color? = null, val ground: Color? = null)

fun speakerSkin(tokens: KamprTokens, speaker: Speaker, agent: String?): SpeakerSkin {
    val color = tokens.color
    return when (speaker) {
        Speaker.You -> SpeakerSkin(color.accent, "you")

        // A person's message the harness has not reached, and the label says outright that it is
        // waiting. Not "you": the queue is the pane's, and a prompt in it may have been sent from
        // the desk.
        Speaker.Queued -> SpeakerSkin(color.mute, "queued", mark = color.line, ground = color.bg)

        Speaker.Sending -> SpeakerSkin(color.mute, "sending…", mark = color.line, ground = color.bg)

        Speaker.Undelivered -> SpeakerSkin(color.blocked, "not delivered", mark = color.blocked)

        Speaker.Unseen -> SpeakerSkin(color.working, "not seen yet", mark = color.working)

        Speaker.Agent -> SpeakerSkin(color.dim, agent ?: "agent", bubble = false)

        Speaker.Summary -> SpeakerSkin(color.mute, "compacted", bubble = false)
    }
}

@Composable
fun speakerSkin(speaker: Speaker, agent: String?): SpeakerSkin = speakerSkin(Kampr.tokens, speaker, agent)

// Where a piece sits in its block. The pieces are separate list items on purpose: a reply of a
// hundred steps composed whole is a hundred tool rows laid out to show four of them.
enum class BlockEdge { Head, Middle, Foot, Only }

fun blockEdge(before: String?, block: String, after: String?): BlockEdge = when {
    before != block && after != block -> BlockEdge.Only
    before != block -> BlockEdge.Head
    after != block -> BlockEdge.Foot
    else -> BlockEdge.Middle
}

val BLOCK_GAP = 24.dp
private val ASK_GAP = 6.dp
private val PIECE_GAP = 4.dp
private val BUBBLE_INSET = 48.dp
private val BUBBLE_MOST = 720.dp

// `fit` narrows a bubble to its words. Only for prose: a table is a subcompose layout, which has
// no intrinsics to answer with.
@Composable
fun BlockFrame(
    skin: SpeakerSkin,
    edge: BlockEdge,
    modifier: Modifier = Modifier,
    fit: Boolean = false,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = Kampr.tokens
    val foot = edge == BlockEdge.Foot || edge == BlockEdge.Only
    val below = when {
        !foot -> PIECE_GAP
        skin.bubble -> ASK_GAP
        else -> BLOCK_GAP
    }
    if (!skin.bubble) {
        Column(
            modifier.fillMaxWidth().padding(bottom = below),
            verticalArrangement = Arrangement.spacedBy(2.dp),
            content = content,
        )
        return
    }
    val shape = RoundedCornerShape(tokens.radii.lg)
    Box(modifier.fillMaxWidth().padding(start = BUBBLE_INSET, bottom = below), contentAlignment = Alignment.TopEnd) {
        Column(
            Modifier
                .widthIn(max = BUBBLE_MOST)
                .then(if (fit) Modifier.width(IntrinsicSize.Max) else Modifier.fillMaxWidth())
                .background(skin.ground ?: tokens.color.raise, shape)
                .edge(skin.mark?.let { BorderSpec(1.dp, it) } ?: tokens.card, shape)
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            content = content,
        )
    }
}
