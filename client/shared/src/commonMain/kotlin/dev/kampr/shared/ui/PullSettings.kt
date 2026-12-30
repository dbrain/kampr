package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PullRule
import dev.kampr.shared.model.PullsBook
import dev.kampr.shared.model.muted
import dev.kampr.shared.model.ruleFor
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.PullNotify
import dev.kampr.shared.wire.Pulls

private val CHOICES = listOf(null to "Default", PullNotify.Named to "Named", PullNotify.List to "List", PullNotify.Muted to "Muted")

@Composable
internal fun PullSettings(repo: String, pulls: Pulls, book: PullsBook, onNotify: (String, PullNotify?) -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        KText(pulls.ruleFor(repo).words(), tokens.type.captionSmall, tokens.color.dim, maxLines = 4)
        for (name in listOf(repo, repo.substringBefore('/')).distinct()) {
            val shown = plainText(name)
            val own = pulls.notify[name]
            KText(if ('/' in name) "Only $shown" else "All of $shown", tokens.type.captionSmall, tokens.color.mute)
            JoinedTabs(
                CHOICES.map { it.second },
                CHOICES.indexOfFirst { it.first?.wire == own },
                { onNotify(name, CHOICES[it].first) },
                Modifier.fillMaxWidth(),
                what = "for $shown",
            )
            SaveStanding(name, book)
        }
    }
}

@Composable
private fun SaveStanding(name: String, book: PullsBook) {
    val tokens = Kampr.tokens
    if (name in book.saving) KText("Saving…", tokens.type.captionSmall, tokens.color.mute)
    book.unsaved[name]?.let { KText("Not saved · $it", tokens.type.captionSmall, tokens.color.blocked, maxLines = 3) }
}

// What a mute hides has no row left to change it from.
@Composable
internal fun MutedPulls(pulls: Pulls, book: PullsBook, onNotify: (String, PullNotify?) -> Unit) {
    val muted = pulls.muted
    if (muted.isEmpty()) return
    val tokens = Kampr.tokens
    PageSection("Muted")
    for (name in muted) {
        key(name) {
            PageRow(gap = 6.dp) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    KText(plainText(name), tokens.type.body, tokens.color.text, Modifier.weight(1f), overflow = ELIDE_MIDDLE)
                    QuietAction("Unmute", { onNotify(name, null) }, enabled = name !in book.saving, label = "Unmute ${plainText(name)}")
                }
                SaveStanding(name, book)
            }
        }
    }
}

private fun PullRule.words(): String {
    val does = when (mode) {
        PullNotify.Named.wire -> "Marked when you are asked by name, answered, or your review is dismissed. The rest is only listed."
        PullNotify.List.wire -> "Listed, and never marked."
        PullNotify.Muted.wire -> "Hidden."
        else -> null
    }
    val name = CHOICES.firstOrNull { it.first?.wire == mode }?.second ?: plainText(mode)
    return listOfNotNull("In force: $name, ${from?.let { "set for ${plainText(it)}" } ?: "the default"}.", does).joinToString(" ")
}
