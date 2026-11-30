package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.md.Markdown
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.Surface
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Turn

const val PLAN_ROLE = "plan"

enum class PlanStanding(val says: String) {
    Waiting("Waiting for you"),
    Approved("Approved"),
    SentBack("Changes asked for"),
}

fun planStanding(tool: Block.Tool): PlanStanding = when (tool.state) {
    TOOL_RUNNING -> PlanStanding.Waiting
    TOOL_ERROR -> PlanStanding.SentBack
    else -> PlanStanding.Approved
}

fun isPlan(pending: ServerMsg.Pending): Boolean = pending.kind == "plan" || (pending.source == "hook" && pending.header == "Plan")

// The plan the pane is waiting on, for the foot of the transcript. Claude's own record of the call
// is written only once it is answered (#42), so until then the question is the one thing carrying
// it; a source that says both is drawn once.
fun standingPlan(pending: ServerMsg.Pending?, turns: List<Turn>): String? {
    val plan = pending?.takeIf { it.question != null && isPlan(it) }?.context ?: return null
    val said = turns.takeLast(RECENT).any { turn ->
        groupBlocks(turn.blocks).any { it is Piece.Plan && planStanding(it.tool) == PlanStanding.Waiting }
    }
    return plan.takeIf { !said }
}

private const val RECENT = 8

// What was presented is the reading, so it stands open; a plan that was sent back has been replaced
// by the next one, so it is put away.
fun planOpen(standing: PlanStanding, toggled: Boolean): Boolean = (standing != PlanStanding.SentBack) != toggled

@Composable
fun PlanCard(
    plan: String,
    standing: PlanStanding,
    open: Boolean,
    onToggle: (() -> Unit)?,
    query: String,
    modifier: Modifier = Modifier,
    said: String? = null,
    near: List<String> = emptyList(),
) {
    val tokens = Kampr.tokens
    val tone = standing.tone()
    Surface(modifier.fillMaxWidth(), background = tokens.color.surface, radius = tokens.radii.md) {
        Column(Modifier.padding(horizontal = 14.dp)) {
            DisableSelection {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .touchable(LANDSCAPE_TOUCH)
                        .then(
                            if (onToggle == null) {
                                Modifier
                            } else {
                                Modifier.action(if (open) "Hide the plan, ${standing.says}" else "Show the plan, ${standing.says}", onToggle, selected = open)
                            },
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    IconGlyph(ConversationIcons.plan, 14.dp, tone)
                    KText("Plan", tokens.type.bodyStrong, tokens.color.text)
                    KText(standing.says, tokens.type.captionSmall, tone, Modifier.weight(1f), maxLines = 1)
                    CopyGlyph(plan, "plan")
                    if (onToggle != null) FoldGlyph(open)
                }
            }
            if (open) {
                Markdown(plan, query, Modifier.fillMaxWidth().padding(bottom = 14.dp), near = near)
            }
            if (said != null) {
                Column(Modifier.padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    KText("You said", tokens.type.metaSmall, tokens.color.mute)
                    KText(said, tokens.type.body, tokens.color.text, maxLines = Int.MAX_VALUE)
                }
            }
            if (!open && said == null) Box(Modifier.height(2.dp))
        }
    }
}

@Composable
private fun PlanStanding.tone(): Color = when (this) {
    PlanStanding.Waiting -> Kampr.tokens.color.blocked
    PlanStanding.Approved -> Kampr.tokens.color.done
    PlanStanding.SentBack -> Kampr.tokens.color.dim
}
