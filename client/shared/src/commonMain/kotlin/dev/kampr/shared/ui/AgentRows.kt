package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentRuns
import dev.kampr.shared.theme.Kampr

fun agentSpoken(agent: AgentRuns): String = "Agent ${agent.name}, ${agent.running} running of ${agent.runs.size}"

@Composable
fun AgentSection(node: String, agent: AgentRuns, ctx: HerdRowsCtx) {
    val open = ctx.folds.open(node, agent.fold)
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(ctx.look.gap)) {
        AgentHeading(agent, open, ctx) { ctx.onFold(node, agent.fold, !open) }
        if (open) Nested(ctx.look.gap) { for (pane in agent.runs) PaneItem(pane, ctx) }
    }
}

@Composable
private fun AgentHeading(agent: AgentRuns, open: Boolean, ctx: HerdRowsCtx, onToggle: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = ctx.look.control)
            .asHeading()
            .action(agentSpoken(agent), onToggle, state = if (open) "expanded" else "collapsed")
            .padding(start = ctx.look.inset, top = ctx.look.headingTop, bottom = ctx.look.headingBottom),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        IconGlyph(if (open) KamprIcons.chevronDown else KamprIcons.chevronRight, 10.dp, tokens.color.mute)
        LabelText(agent.name, tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f, fill = false))
        if (agent.running > 0) KText("${agent.running} running", tokens.type.captionSmall, tokens.color.working)
        KText("${agent.runs.size}", tokens.type.captionSmall, tokens.color.dim)
    }
}
