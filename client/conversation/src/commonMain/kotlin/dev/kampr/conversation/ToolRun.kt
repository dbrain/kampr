package dev.kampr.conversation

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable

// Three, not two: a row reading "2 tool calls" costs a tap and saves one line of screen, and the
// reader who tapped it has to tap again to get back what they could already see.
const val TOOL_RUN_MIN = 3

// The collapsed row, and the first of the two taps: this one hands back the individual calls, and
// each of those still opens its own output. A run that hid a failure or a call still in flight
// would be a broken thing wearing a healthy face (#233), so both are on the row and in its label
// before anyone taps anything.
@Composable
fun ToolRunCard(
    row: TranscriptRow.Run,
    expanded: Boolean,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
    calls: @Composable () -> Unit,
) {
    val tokens = Kampr.tokens
    val tools = row.tools
    val failed = tools.count { it.state == TOOL_ERROR }
    val running = tools.count { it.state == TOOL_RUNNING }
    val names = tools.map { it.name }.distinct()
    val tone = when {
        failed > 0 -> tokens.color.blocked
        running > 0 -> tokens.color.working
        else -> tokens.color.dim
    }
    val outcome = listOfNotNull(
        if (failed > 0) "$failed failed" else null,
        if (running > 0) "$running running" else null,
    ).joinToString(", ")
    val held = "${tools.size} tool calls, ${names.joinToString(", ")}" +
        if (outcome.isEmpty()) "" else ", $outcome"
    Column(modifier) {
        ToolLine(
            Modifier
                .touchable(LANDSCAPE_TOUCH)
                .action(if (expanded) "Hide $held" else "Show $held", onToggle, selected = expanded),
        ) {
            ToolGlyph(KamprIcons.tool, tone)
            KText("${tools.size} tool calls", tokens.type.caption, tokens.color.dim)
            KText(names.joinToString(" · "), tokens.type.meta, tokens.color.mute, Modifier.weight(1f, fill = false), maxLines = 1)
            if (outcome.isNotEmpty()) KText(outcome, tokens.type.captionSmall, tone)
            FoldGlyph(expanded)
        }
        if (expanded) Column(Modifier.padding(start = 24.dp)) { calls() }
    }
}
