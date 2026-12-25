package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AgentStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.TriageItem
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.statusOf
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.parseIsoMillis
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.NodeInfo

// What agent devices are waiting on, and the answer. Empty for a device that may not give one.
class Asks(val waiting: List<Approval>, val nodes: List<NodeInfo>, val decide: (String, Decision) -> Unit)

val NO_ASKS = Asks(emptyList(), emptyList()) { _, _ -> }

data class News(val said: String, val status: AgentStatus, val more: Int, val waiting: Int = 0)

// The newest thing somebody has not seen, and how many more there are. `herd` is without the
// finishes this device has read, and `triage` without the questions it put away.
fun newsOf(herd: Herd, triage: List<TriageItem>, asks: Asks): News? {
    fun at(stamp: String?) = parseIsoMillis(stamp) ?: 0.0
    val all = asks.waiting.map { it.at * 1000.0 to ("${it.asker} asks to ${it.summary}" to AgentStatus.Blocked) } +
        triage.map { at(it.pane.updatedAt) to ("${paneTitle(it.pane)} needs you" to AgentStatus.Blocked) } +
        herd.panes.filter { it.fleet == null && statusOf(it) == AgentStatus.Done }.map { at(it.updatedAt) to ("${paneTitle(it)} finished" to AgentStatus.Done) }
    val (said, status) = all.maxByOrNull { it.first }?.second ?: return null
    return News(said, status, all.size - 1, asks.waiting.size + triage.size)
}

private const val NOTHING = "Nothing new"

private fun News?.spoken(): String = when {
    this == null -> "What happened. $NOTHING"
    more > 0 -> "What happened. $said, and $more more"
    else -> "What happened. $said"
}

// One line of one height at the foot of the list, whatever there is to say, so news never pushes a
// row (docs/36 §5).
@Composable
fun NewsSlot(news: News?, height: Dp, active: Boolean, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    Row(
        modifier
            .height(height)
            .let { if (active) it.background(tokens.color.raise) else it }
            .announce(news.spoken(), urgent = (news?.waiting ?: 0) > 0)
            .action(news.spoken(), onOpen, selected = active)
            .padding(start = 16.dp, end = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        DisableSelection {
            Mark(news?.let { statusColor(it.status) } ?: tokens.color.idle, news?.let { statusShape(it.status) } ?: MarkShape.Speck, 8.dp)
            KText(news?.said ?: NOTHING, tokens.type.captionSmall.copy(fontWeight = tokens.label.weight), if (news == null) tokens.color.mute else tokens.color.text, Modifier.weight(1f))
            news?.more?.takeIf { it > 0 }?.let { KText("+$it", tokens.type.micro, tokens.color.mute) }
        }
    }
}

@Composable
fun NewsTile(news: News?, size: Dp, active: Boolean, onOpen: () -> Unit) {
    val tokens = Kampr.tokens
    Box(
        Modifier.fillMaxWidth().height(size).let { if (active) it.background(tokens.color.raise) else it }.action(news.spoken(), onOpen, selected = active),
        contentAlignment = Alignment.Center,
    ) {
        Mark(news?.let { statusColor(it.status) } ?: tokens.color.idle, news?.let { statusShape(it.status) } ?: MarkShape.Speck, 9.dp)
        Hint(news.spoken())
    }
}

@Composable
fun SettingsAction(label: String, size: Dp, onSettings: () -> Unit) {
    Box(Modifier.size(size).fillMaxHeight().action(label, onSettings), contentAlignment = Alignment.Center) {
        IconGlyph(KamprIcons.gear, 16.dp, Kampr.tokens.color.dim)
        Hint(label)
    }
}
