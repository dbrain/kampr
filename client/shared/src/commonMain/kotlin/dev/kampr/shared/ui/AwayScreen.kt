package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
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
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.wire.AwayAgent
import dev.kampr.shared.wire.AwaySummary

private val WINDOWS = listOf(null to "Since you left", 1 to "1 h", 8 to "8 h", 24 to "24 h")
private const val FILES = 12

class AwayActions(
    val onBack: () -> Unit,
    val onOpen: (AwayAgent) -> Unit,
    // Null on a device that may not read files.
    val onDiff: ((AwayAgent, String) -> Unit)?,
    // Null on a device that may not spend a machine's plan.
    val onSummarise: ((AwayAgent) -> Unit)?,
)

// docs/35: what every agent did since this device was last looked at, what wants somebody first.
@Composable
fun AwayScreen(book: AwayBook, herd: Herd, now: Double, actions: AwayActions, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val names = herd.nodes.associate { it.id to it.name }
    val agents = book.agents
    val summarises = actions.onSummarise != null && agents.any(book::canSummarise)
    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 20.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            BackAction("Back", actions.onBack)
            KText("While you were away", tokens.type.screenTitle, tokens.color.text, Modifier.weight(1f).asHeading())
        }
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).widthIn(max = 720.dp).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for ((hours, words) in WINDOWS) {
                    val said = if (hours == null) "Since you left" else "The last $words"
                    Choice(words, said, hours == book.hours, Modifier.weight(if (hours == null) 2f else 1f)) { book.open(now, hours) }
                }
            }
            if (book.hours == null) {
                KText("The last ${spanWords((now / 1000).toLong() - book.since)}", tokens.type.captionSmall, tokens.color.mute)
            }
            for (agent in agents) {
                key(agent.pane) { AwayCard(agent, book, herd, names[agent.pane.substringBefore('/')].orEmpty(), actions) }
            }
            if (book.waiting.isNotEmpty()) {
                val who = book.waiting.map { names[it] ?: it }.sorted().joinToString(", ")
                KText("Asking $who…", tokens.type.caption, tokens.color.mute, maxLines = 3)
            } else if (agents.isEmpty()) {
                KText("No agent did anything.", tokens.type.caption, tokens.color.mute)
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
            Toggle(book.offers, "Offer this when I come back", "After half an hour or more away, when an agent has news.", book::offer)
            Box(Modifier.height(20.dp))
        }
    }
}

@Composable
private fun AwayCard(agent: AwayAgent, book: AwayBook, herd: Herd, machine: String, actions: AwayActions) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.lg)
    val title = herd.panes.firstOrNull { it.id == agent.pane }?.let(::paneTitle) ?: agent.agent
    Column(
        Modifier.fillMaxWidth().background(tokens.color.surface, shape).edge(tokens.card, shape).padding(horizontal = 15.dp, vertical = 13.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            Mark(agent.tone(tokens), if (agent.wantsYou) MarkShape.Square else MarkShape.Circle)
            KText(title, tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f).asHeading())
            KText(agent.standing(), tokens.type.captionSmall, agent.tone(tokens))
        }
        val worked = agent.busy.takeIf { it >= 60 }?.let { "worked ${spanWords(it)}" }
        KText(listOfNotNull(machine, agent.agent.takeIf { it !in title }, worked).joinToString(" · "), tokens.type.captionSmall, tokens.color.mute)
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
        AwayButtons(agent, title, book, actions)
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AwayButtons(agent: AwayAgent, title: String, book: AwayBook, actions: AwayActions) {
    val forwards = LocalForwards.current
    val browser = LocalUriHandler.current
    val node = agent.pane.substringBefore('/')
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        PrimaryAction("Open", { actions.onOpen(agent) }, style = Kampr.tokens.type.buttonSmall, vertical = 10.dp, label = "Open $title")
        val root = agent.repo?.root
        if (actions.onDiff != null && root != null) QuietAction("Diff", { actions.onDiff(agent, root) }, label = "What changed in $title")
        for (link in agent.links) {
            QuietAction(link.short(), {
                val target = forwards.targetOf(node, link.url)
                if (target != null) forwards.open(target.nodeId, target.port, browser) else browser.openUri(link.url)
            }, label = "Open ${link.url}")
        }
        if (actions.onSummarise != null && agent.summary == null && book.canSummarise(agent)) {
            val asking = agent.pane in book.summarising
            QuietAction(
                if (asking) "Summarising…" else "Summarise",
                { actions.onSummarise(agent) },
                enabled = !asking,
                label = "Summarise $title, using that machine's Claude plan",
            )
        }
    }
}

private val AwayAgent.wantsYou: Boolean get() = state == "asking" || state == "stuck"

private fun AwayAgent.tone(tokens: KamprTokens): Color = when (state) {
    "asking", "stuck" -> tokens.color.blocked
    "working" -> tokens.color.working
    "finished" -> tokens.color.done
    else -> tokens.color.idle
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
