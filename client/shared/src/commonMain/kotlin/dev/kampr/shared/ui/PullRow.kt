package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PullsBook
import dev.kampr.shared.model.botLine
import dev.kampr.shared.model.facts
import dev.kampr.shared.model.name
import dev.kampr.shared.model.reason
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls

private val MARK = 8.dp
private val MARK_ROOM = 17.dp

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PullRow(row: PullRequest, pulls: Pulls, book: PullsBook, now: Double, actions: PullsActions) {
    val tokens = Kampr.tokens
    var setting by remember { mutableStateOf(false) }
    val name = row.name()
    Column(Modifier.fillMaxWidth().ruled()) {
        Row(Modifier.fillMaxWidth()) {
            PullWords(row, name, now, Modifier.weight(1f), actions.onOpen)
            if (actions.onNotify != null && row.repo.isNotEmpty()) {
                val said = if (setting) "Less about $name" else "More about $name"
                GlyphTarget(KamprIcons.ellipsis, said, tokens.color.dim, { setting = !setting }, Modifier.padding(top = 4.dp, end = 4.dp))
            }
        }
        val sessions = actions.sessions(row)
        if (sessions.isNotEmpty()) {
            FlowRow(
                Modifier.padding(start = PAGE_EDGE + MARK_ROOM, end = PAGE_EDGE, bottom = 13.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                for (session in sessions) {
                    val where = listOf(session.name, session.machine).map(::plainText).filter { it.isNotEmpty() }.joinToString(" on ")
                    CommandButton(where, { actions.onSession(session.pane) }, KamprIcons.shell, label = "Open the session $where, which has $name checked out")
                }
            }
        }
        if (setting && actions.onNotify != null) {
            Column(Modifier.padding(start = PAGE_EDGE + MARK_ROOM, end = PAGE_EDGE, bottom = 13.dp), verticalArrangement = Arrangement.spacedBy(13.dp)) {
                actions.onAutomate?.let { automate -> QuietAction("Automate…", { automate(row) }, label = "Automate something about $name") }
                PullSettings(row.repo, pulls, book, actions.onNotify)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PullWords(row: PullRequest, name: String, now: Double, modifier: Modifier, onOpen: (PullRequest) -> Unit) {
    val tokens = Kampr.tokens
    val title = plainText(row.title)
    val reason = row.reason(now)
    val facts = row.facts()
    val bot = row.botLine(now)
    val spoken = listOfNotNull("Open $name", title, reason, "worth interrupting you for".takeIf { row.loud }, *facts.map { it.text }.toTypedArray(), bot).filter { it.isNotEmpty() }.joinToString(", ")
    val pressed = if (httpsUrl(row.url) == null) Modifier else Modifier.action(spoken, { onOpen(row) })
    Row(modifier.touchable().then(pressed).padding(start = PAGE_EDGE, top = 13.dp, bottom = 13.dp, end = 8.dp)) {
        Box(Modifier.width(MARK_ROOM).padding(top = 5.dp)) { if (row.loud) Mark(tokens.color.blocked, MarkShape.Circle, MARK) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            KText(name, tokens.type.captionSmall, tokens.color.mute, overflow = ELIDE_MIDDLE)
            if (title.isNotEmpty()) KText(title, tokens.type.bodyStrong, tokens.color.text, maxLines = 2)
            if (reason.isNotEmpty()) KText(reason, tokens.type.caption, tokens.color.dim, maxLines = 2)
            if (facts.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    for (fact in facts) KText(fact.text, tokens.type.captionSmall, if (fact.bad) tokens.color.blocked else tokens.color.mute)
                }
            }
            bot?.let { KText(it, tokens.type.micro, tokens.color.mute) }
        }
    }
}
