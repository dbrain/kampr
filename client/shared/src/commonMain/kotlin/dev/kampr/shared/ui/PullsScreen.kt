package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PullSection
import dev.kampr.shared.model.PullsBook
import dev.kampr.shared.model.accountLines
import dev.kampr.shared.model.sections
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.relativeSeconds
import dev.kampr.shared.wire.PullNotify
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls

class PullsActions(
    val onClose: () -> Unit,
    // Null while there is nobody to ask.
    val onRefresh: (() -> Unit)?,
    val onOpen: (PullRequest) -> Unit,
    // Null on a device that may not write.
    val onNotify: ((String, PullNotify?) -> Unit)?,
    val onAutomate: ((PullRequest) -> Unit)? = null,
    val onSession: (String) -> Unit = {},
    val sessions: (PullRequest) -> List<PullSession> = { emptyList() },
)

// A session with a pull request's branch checked out.
@Immutable
class PullSession(val pane: String, val name: String, val machine: String)

@Composable
fun PullsScreen(book: PullsBook, machines: Map<String, String>, now: Double, actions: PullsActions, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val pulls = book.pulls
    val target = if (LocalPageWide.current) LANDSCAPE_TOUCH else TOUCH
    Page(
        "Pull requests",
        onBack = null,
        modifier,
        aside = book.freshness(now),
        actions = {
            val refresh = actions.onRefresh
            val idle = refresh != null && !book.waiting
            GlyphTarget(KamprIcons.restart, "Ask GitHub again", if (idle) tokens.color.dim else tokens.color.mute, { refresh?.invoke() }, target = target, enabled = idle)
            CloseAction("Close pull requests", actions.onClose, target = target)
        },
    ) {
        (connectionWord(LocalConnectionStatus.current) ?: book.failed?.let { "Not updated · $it" })?.let { Said(it) }
        book.unmarked?.let { Said("Not marked as seen · $it") }
        if (pulls == null) {
            if (book.waiting) PageNote("Asking the machines that have gh logged in…")
            return@Page
        }
        val sections = pulls.sections()
        for (section in sections) key(section.group) { Section(section, pulls, book, now, actions) }
        if (pulls.accounts.isEmpty()) {
            PageNote("No machine in this herd has GitHub's gh logged in. Install gh on one of them, run gh auth login in a terminal there, then ask again.")
        } else if (sections.isEmpty()) {
            PageNote("No pull requests to show")
        }
        actions.onNotify?.let { MutedPulls(pulls, book, it) }
        val accounts = accountLines(pulls.accounts, machines)
        if (accounts.isNotEmpty()) {
            PageSection("Accounts")
            Column(Modifier.padding(horizontal = PAGE_EDGE, vertical = 13.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (line in accounts) KText(line, tokens.type.caption, tokens.color.dim, maxLines = 4)
                if (pulls.accounts.any { it.trouble != null }) {
                    KText("Where a login no longer works, run gh auth login in a terminal on that machine.", tokens.type.captionSmall, tokens.color.mute, maxLines = 4)
                }
                if (pulls.accounts.any { it.blocked.isNotEmpty() }) {
                    KText("One machine is enough: run gh auth refresh there, and authorise the organisation when GitHub asks.", tokens.type.captionSmall, tokens.color.mute, maxLines = 4)
                }
            }
        }
    }
}

@Composable
private fun Said(text: String) {
    val tokens = Kampr.tokens
    PageRow { KText(text, tokens.type.caption, tokens.color.blocked, maxLines = 4) }
}

private fun PullsBook.freshness(now: Double): String? {
    val at = pulls?.at ?: return null
    val age = relativeSeconds(at, now)
    val said = if (age == "now") "Just now" else "$age ago"
    return if (waiting) "$said, asking again" else said
}

@Composable
private fun Section(section: PullSection, pulls: Pulls, book: PullsBook, now: Double, actions: PullsActions) {
    var open by rememberSaveable { mutableStateOf(!section.folded) }
    if (section.folded) FoldedHeading(section, open) { open = !open } else PageSection("${section.title} · ${section.count}")
    if (!open) return
    for (row in section.rows) key(row.url) { PullRow(row, pulls, book, now, actions) }
    if (section.unsent > 0) PageNote(if (section.rows.isEmpty()) "${section.unsent} not shown here" else "${section.unsent} more not shown here", Modifier.fillMaxWidth())
}

@Composable
private fun FoldedHeading(section: PullSection, open: Boolean, onToggle: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier
            .fillMaxWidth()
            .ruled()
            .touchable()
            .asHeading()
            .action("${section.title}, ${section.count}", onToggle, state = if (open) "expanded" else "collapsed")
            .padding(horizontal = PAGE_EDGE),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        IconGlyph(if (open) KamprIcons.chevronDown else KamprIcons.chevronRight, 11.dp, tokens.color.mute)
        KText(section.title, tokens.type.body, tokens.color.dim, Modifier.weight(1f))
        KText("${section.count}", tokens.type.captionSmall, tokens.color.mute)
    }
}
