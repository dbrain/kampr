package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AutoNames
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.model.queuedWord
import dev.kampr.shared.model.summary
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoStarter

class AutosActions(
    val onBack: () -> Unit,
    val onNew: () -> Unit,
    val onEdit: (AutoRule) -> Unit,
    val onPane: (String) -> Unit,
    val onUrl: (String) -> Unit,
    val onStarter: (AutoStarter) -> Unit,
)

@Composable
fun AutosScreen(book: AutosBook, names: AutoNames, now: Double, actions: AutosActions, modifier: Modifier = Modifier) {
    val autos = book.autos
    Page(
        "Automations",
        actions.onBack,
        modifier,
        actions = {
            if (autos != null && book.changes) GlyphTarget(KamprIcons.plus, "New automation", Kampr.tokens.color.accent, actions.onNew)
        },
    ) {
        AutoNews(book, actions.onPane)
        if (autos == null) {
            if (book.asking) PageNote("Asking for the automations…")
            return@Page
        }
        if (book.changes) {
            PageRow {
                Toggle(autos.paused, "Stop all automations", "Only the built-in notifications keep coming.", book::pause)
            }
        } else if (autos.paused) {
            PageNote("All automations are stopped. Only the built-in notifications keep coming.")
        }
        if (autos.waiting.isNotEmpty()) {
            PageSection("Waiting on you · ${autos.waiting.size}")
            for (one in autos.waiting) key(one.id) { WaitingRow(one, book, now, actions.onUrl) }
        }
        if (autos.queue.isNotEmpty()) {
            PageSection("Up next · ${autos.queue.size}")
            for (one in autos.queue) key(one.id) { QueuedRow(one, autos, book, now, actions.onUrl) }
        }
        val first = book.changes && autos.starters.isNotEmpty() && autos.rules.all { it.builtin }
        if (first) {
            PageSection("Make your first one")
            for (starter in autos.starters) StarterRow(starter, starter.rule.summary(autos, names)) { actions.onStarter(starter) }
            NavRow(KamprIcons.plus, "Start from nothing", "Choose when it starts and what it does", "Start a new automation from nothing", actions.onNew)
        }
        PageSection(if (first) "Built in" else "Automations")
        if (autos.rules.isEmpty()) PageNote(if (book.changes) "None yet. Press + to make one." else "None yet.")
        for (rule in autos.rules) key(rule.id) { RuleRow(rule, autos, names, now, book, { actions.onEdit(rule) }) }
        if (autos.log.isNotEmpty()) {
            PageSection("Lately")
            for (one in autos.log) LoggedRow(one, now, actions)
        }
    }
}

// What stands over every page of these: the connection, a refusal, and what the last press did.
@Composable
internal fun AutoNews(book: AutosBook, onPane: (String) -> Unit) {
    val tokens = Kampr.tokens
    val wrong = connectionWord(LocalConnectionStatus.current) ?: book.refused?.let { "Not done · $it" } ?: book.failed?.let { "Not updated · $it" }
    if (wrong != null) PageRow { KText(wrong, tokens.type.caption, tokens.color.blocked, Modifier.announce(wrong), maxLines = 4) }
    book.did?.let { did ->
        PageRow {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                val said = listOf(if (did.queued == null) "Done" else "Not started yet", did.what, did.queued?.let(::queuedWord).orEmpty()).filter { it.isNotEmpty() }.joinToString(" · ")
                KText(said, tokens.type.caption, if (did.queued == null) tokens.color.done else tokens.color.text, Modifier.weight(1f).announce(said), maxLines = 3)
                did.pane?.let { QuietAction("Open the session", { onPane(it) }) }
            }
        }
    }
}
