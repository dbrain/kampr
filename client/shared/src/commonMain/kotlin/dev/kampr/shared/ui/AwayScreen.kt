package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AwayBook
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.TriageItem
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.util.relativeSeconds
import dev.kampr.shared.util.relativeTime
import dev.kampr.shared.wire.AwayAgent
import dev.kampr.shared.wire.AwaySummary

private val WINDOWS = listOf(null to "Since you left", 1 to "1 h", 8 to "8 h", 24 to "24 h")
private const val FILES = 12

class AwayActions(
    val onClose: () -> Unit,
    val onOpen: (String) -> Unit,
    val onDismiss: (TriageItem) -> Unit,
    // Null on a device that may not type into a pane.
    val onApprove: ((TriageItem) -> Unit)?,
    // Null on a device that may not read files.
    val onDiff: ((AwayAgent, String) -> Unit)?,
    // Null on a device that may not spend a machine's plan.
    val onSummarise: ((AwayAgent) -> Unit)?,
)

private val EDGE = 16.dp

// What the notification slot opens (docs/36 §4, §5): what is waiting on somebody and its answers,
// then what every agent did since this device was last looked at.
@Composable
fun AwayScreen(
    book: AwayBook,
    herd: Herd,
    triage: List<TriageItem>,
    asks: Asks,
    now: Double,
    actions: AwayActions,
    wide: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    val names = herd.nodes.associate { it.id to it.name }
    val asking = triage.mapTo(HashSet()) { it.pane.id }
    val agents = book.agents.filter { it.pane !in asking }
    val summarises = actions.onSummarise != null && agents.any(book::canSummarise)
    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        Row(
            Modifier.fillMaxWidth().padding(start = EDGE, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            KText("What happened", if (wide) tokens.type.bodyStrong else tokens.type.paneTitle, tokens.color.text, Modifier.asHeading())
            KText(book.freshness(now), tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f))
            CloseAction("Close what happened", actions.onClose, target = if (wide) LANDSCAPE_TOUCH else TOUCH)
        }
        Rule()
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.widthIn(max = 760.dp).fillMaxWidth()) {
                Joined(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp)) {
                    for ((hours, words) in WINDOWS) {
                        val said = if (hours == null) "Since you left" else "The last $words"
                        Choice(words, said, hours == book.hours, Modifier.weight(if (hours == null) 2f else 1f)) { book.open(now, hours) }
                    }
                }
                Rule()
                for (item in triage) key(item.pane.id) { Asked(item, names[item.pane.nodeId].orEmpty(), now, actions) }
                for (approval in asks.waiting) {
                    key(approval.id) {
                        Box(Modifier.padding(horizontal = EDGE, vertical = 13.dp)) { ApprovalNotice(approval, asks.nodes) { asks.decide(approval.id, it) } }
                        Rule()
                    }
                }
                for (agent in agents) key(agent.pane) { AwayEntry(agent, book, herd, names[agent.pane.substringBefore('/')].orEmpty(), now, actions) }
                Column(Modifier.padding(horizontal = EDGE, vertical = 13.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (agents.isEmpty()) {
                        val who = book.waiting.map { names[it] ?: it }.sorted().joinToString(", ")
                        KText(if (who.isEmpty()) "No agent did anything." else "Asking $who…", tokens.type.caption, tokens.color.mute, maxLines = 3)
                    }
                    for ((node, why) in book.failed) {
                        KText("${names[node] ?: node} · $why", tokens.type.captionSmall, tokens.color.mute, maxLines = 3)
                    }
                    if (summarises) {
                        KText(
                            "Summarise asks a small Claude model on that agent's own machine, and uses its plan. Nothing is asked until you press it.",
                            tokens.type.captionSmall,
                            tokens.color.mute,
                            maxLines = 4,
                        )
                    }
                }
                Box(Modifier.height(LocalSafeArea.current.bottom + 12.dp))
            }
        }
    }
}

private fun AwayBook.freshness(now: Double): String {
    val at = toldAt ?: return ""
    val age = relativeSeconds(at, now)
    val updated = if (age == "now") "Updated just now" else "Updated $age ago"
    return if (waiting.isEmpty()) updated else "$updated, asking again"
}

@Composable
private fun Rule() = Box(Modifier.fillMaxWidth().height(1.dp).background(Kampr.tokens.color.line))

@Composable
private fun Entry(title: String, tone: Color, shape: MarkShape, aside: String, content: @Composable ColumnScope.() -> Unit) {
    val tokens = Kampr.tokens
    Column(Modifier.fillMaxWidth().padding(horizontal = EDGE, vertical = 13.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            Mark(tone, shape, 8.dp)
            KText(title, tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f).asHeading())
            KText(aside, tokens.type.captionSmall, tokens.color.mute)
        }
        content()
    }
    Rule()
}

// Where it happened on the left and what can be done about it on the right, on one line while they
// fit and under each other when they do not.
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Foot(where: String, actions: @Composable RowScope.() -> Unit) {
    val tokens = Kampr.tokens
    FlowRow(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        KText(where, tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f), maxLines = 2)
        Joined(content = actions)
    }
}

@Composable
private fun Asked(item: TriageItem, machine: String, now: Double, actions: AwayActions) {
    val tokens = Kampr.tokens
    val title = paneTitle(item.pane)
    Entry(title, tokens.color.blocked, MarkShape.Bar, relativeTime(item.pane.updatedAt, now)) {
        KText(item.question ?: "Waiting on you.", tokens.type.body, tokens.color.text, maxLines = 6)
        Foot(machine) {
            QuietAction("Open", { actions.onOpen(item.pane.id) }, label = "Open $title")
            if (actions.onApprove != null && item.approvable && item.question != null) {
                QuietAction("Approve", { actions.onApprove(item) }, label = "Approve, and answer $title with option 1")
            }
            GlyphAction(KamprIcons.cross, "Dismiss $title", tokens.color.dim, TOUCH, chip = 24.dp) { actions.onDismiss(item) }
        }
    }
}

@Composable
private fun AwayEntry(agent: AwayAgent, book: AwayBook, herd: Herd, machine: String, now: Double, actions: AwayActions) {
    val tokens = Kampr.tokens
    val title = herd.panes.firstOrNull { it.id == agent.pane }?.let(::paneTitle) ?: agent.agent
    Entry(title, agent.tone(tokens), agent.shape(), listOfNotNull(agent.standing(), agent.ended.takeIf { it > 0 }?.let { relativeSeconds(it, now) }).joinToString(" · ")) {
        agent.asked?.let {
            val more = if (agent.asks > 1) "  +${agent.asks - 1} more" else ""
            KText("“$it”$more", tokens.type.caption.copy(fontStyle = FontStyle.Italic), tokens.color.dim, maxLines = 3)
        }
        val summary = agent.summary
        if (summary != null) {
            KText(summary.text, tokens.type.body, tokens.color.text, maxLines = 14)
            KText(summary.cost(), tokens.type.micro, tokens.color.mute, maxLines = 2)
        } else {
            agent.did?.let { KText(it, tokens.type.body, tokens.color.text, maxLines = 8) }
        }
        agent.question?.let { Told("Asking · $it", tokens.color.blocked, tokens.color.blockedBg) }
        agent.trouble?.let { Told(it, tokens.color.blocked, tokens.color.blockedBg) }
        Changed(agent)
        book.refused[agent.pane]?.let { KText("No summary · $it", tokens.type.captionSmall, tokens.color.blocked, maxLines = 4) }
        Links(agent)
        val worked = agent.busy.takeIf { it >= 60 }?.let { "worked ${spanWords(it)}" }
        Foot(listOfNotNull(machine, agent.agent.takeIf { it !in title }, worked).joinToString(", ")) {
            QuietAction("Open", { actions.onOpen(agent.pane) }, label = "Open $title")
            val root = agent.repo?.root
            if (actions.onDiff != null && root != null) QuietAction("Diff", { actions.onDiff(agent, root) }, label = "What changed in $title")
            if (actions.onSummarise != null && agent.summary == null && book.canSummarise(agent)) {
                val waiting = agent.pane in book.summarising
                QuietAction(
                    if (waiting) "Summarising…" else "Summarise",
                    { actions.onSummarise(agent) },
                    enabled = !waiting,
                    label = "Summarise $title, using that machine's Claude plan",
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Links(agent: AwayAgent) {
    if (agent.links.isEmpty()) return
    val forwards = LocalForwards.current
    val browser = LocalUriHandler.current
    val node = agent.pane.substringBefore('/')
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (link in agent.links) {
            QuietAction(link.short(), {
                val target = forwards.targetOf(node, link.url)
                if (target != null) forwards.open(target.nodeId, target.port, browser) else browser.openUri(link.url)
            }, label = "Open ${link.url}")
        }
    }
}

@Composable
private fun Told(text: String, tone: Color, ground: Color) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    KText(text, tokens.type.caption, tone, Modifier.fillMaxWidth().background(ground, shape).padding(horizontal = 10.dp, vertical = 7.dp), maxLines = 6)
}

@Composable
private fun Changed(agent: AwayAgent) {
    val tokens = Kampr.tokens
    val facts = agent.facts()
    if (facts.isEmpty()) return
    var open by remember(agent.pane) { mutableStateOf(false) }
    val said = if (open) "Hide the files" else "Show the files"
    val listed = if (agent.files.isEmpty()) Modifier else Modifier.touchable(POINTER_TOUCH).action("$said, $facts", { open = !open })
    Box(listed, contentAlignment = Alignment.CenterStart) {
        KText(if (agent.files.isEmpty()) facts else "$facts ${if (open) "▴" else "▾"}", tokens.type.captionSmall, tokens.color.dim, maxLines = 2)
    }
    if (!open) return
    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
        for (file in agent.files.take(FILES)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                KText(file.path, tokens.type.meta, tokens.color.text, Modifier.weight(1f), overflow = ELIDE_MIDDLE)
                KText("+${file.added} −${file.removed}", tokens.type.meta, tokens.color.mute)
            }
        }
        if (agent.changed > FILES) KText("and ${agent.changed - FILES} more", tokens.type.micro, tokens.color.mute)
        agent.repo?.commits?.forEach { KText("● $it", tokens.type.captionSmall, tokens.color.dim, maxLines = 2) }
    }
}

private fun AwayAgent.tone(tokens: KamprTokens): Color = when (state) {
    "asking", "stuck" -> tokens.color.blocked
    "working" -> tokens.color.working
    "finished" -> tokens.color.done
    else -> tokens.color.idle
}

private fun AwayAgent.shape(): MarkShape = when (state) {
    "asking", "stuck" -> MarkShape.Bar
    "working" -> MarkShape.Half
    "finished" -> MarkShape.Circle
    else -> MarkShape.Ring
}

private fun AwayAgent.standing(): String = when (state) {
    "asking" -> "Needs you"
    "stuck" -> quiet?.takeIf { trouble == null }?.let { "Stuck? Silent ${spanWords(it)}" } ?: "Stuck"
    "working" -> "Still working"
    else -> state.replaceFirstChar(Char::uppercase)
}

private fun AwayAgent.facts(): String = listOfNotNull(
    changed.takeIf { it > 0 }?.let { "${counted(it, "file")} +${files.sumOf { f -> f.added }} −${files.sumOf { f -> f.removed }}" },
    repo?.takeIf { it.committed > 0 }?.let { "${counted(it.committed, "commit")} on ${it.branch ?: "no branch"}" },
    repo?.takeIf { it.uncommitted > 0 && changed > 0 }?.let { "${it.uncommitted} uncommitted" },
    workers.takeIf { it > 0 }?.let { counted(it, "worker") },
).joinToString(" · ")

private fun dev.kampr.shared.wire.AwayLink.short(): String {
    val number = url.trimEnd('/').substringAfterLast('/')
    return if (pr) "PR #$number" else url.substringAfter("://").substringBefore('/').removePrefix("www.")
}

// Four places of a dollar, which is the size of the thing.
private fun AwaySummary.cost(): String {
    val tenths = (usd * 10_000).toLong()
    val dollars = "${tenths / 10_000}.${(tenths % 10_000).toString().padStart(4, '0')}"
    return "$model · ${tokensIn + tokensOut} tokens · $$dollars at list price"
}

private fun counted(count: Int, one: String): String = "$count $one${if (count == 1) "" else "s"}"

internal fun spanWords(seconds: Long): String = when {
    seconds < 3600 -> "${(seconds / 60).coerceAtLeast(0)}m"
    seconds < 86_400 -> "${seconds / 3600}h ${(seconds % 3600 / 60).toString().padStart(2, '0')}m"
    else -> "${seconds / 86_400}d ${seconds % 86_400 / 3600}h"
}
