package dev.kampr.shared.ui

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.facts
import dev.kampr.shared.model.name
import dev.kampr.shared.model.reason
import dev.kampr.shared.model.sections
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.PullRequest
import dev.kampr.shared.wire.Pulls

// The herd's pull requests as the list's third view (docs/37 §5), short: the page has the rest.
class SidePulls(val pulls: Pulls, val sessions: (PullRequest) -> List<PullSession>, val onAll: () -> Unit)

private val MARK = 7.dp
private val MARK_ROOM = 16.dp

@Composable
internal fun SidePullsList(side: SidePulls, ctx: HerdRowsCtx, scroll: ScrollState, modifier: Modifier, inset: PaddingValues) {
    val tokens = Kampr.tokens
    val sections = side.pulls.sections()
    Column(modifier.verticalScroll(scroll).padding(inset)) {
        for (section in sections.filterNot { it.folded }) {
            key(section.group) {
                SectionTitle(section.title, Modifier.padding(start = ctx.look.inset))
                for (row in section.rows) key(row.url) { SidePull(row, side, ctx) }
                if (section.unsent > 0) Elsewhere("${section.unsent} more", ctx, side.onAll)
            }
        }
        if (sections.all { it.folded }) {
            KText("Nothing is waiting on you", tokens.type.caption, tokens.color.dim, Modifier.padding(start = ctx.look.inset, top = 12.dp, bottom = 8.dp))
        }
        Box(Modifier.height(8.dp))
        for (section in sections.filter { it.folded }) Elsewhere("${section.title} · ${section.count}", ctx, side.onAll)
        Elsewhere("All pull requests", ctx, side.onAll)
        Box(Modifier.height(12.dp))
    }
}

@Composable
private fun SidePull(row: PullRequest, side: SidePulls, ctx: HerdRowsCtx) {
    val tokens = Kampr.tokens
    val session = side.sessions(row).firstOrNull()
    val name = row.name()
    val title = plainText(row.title).ifEmpty { name }
    val reason = row.reason(ctx.now())
    val bad = row.facts().firstOrNull { it.bad }?.text
    val leads = session?.let { "opens the session ${plainText(it.name)}" } ?: "opens pull requests"
    val spoken = listOfNotNull(title, name, "waiting on you".takeIf { row.loud }, reason, bad, leads).filter { it.isNotEmpty() }.joinToString(", ")
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = ctx.look.row)
            .action(spoken, { if (session != null) ctx.onOpenPane(session.pane) else side.onAll() })
            .padding(start = ctx.look.inset, end = 8.dp, top = 6.dp, bottom = 6.dp),
    ) {
        DisableSelection {
            Box(Modifier.width(MARK_ROOM).padding(top = 5.dp)) { if (row.loud) Mark(tokens.color.blocked, MarkShape.Circle, MARK) }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                KText(title, tokens.type.body, if (row.loud) tokens.color.text else tokens.color.dim)
                KText("${name.substringAfter('/')} · $reason", tokens.type.captionSmall, tokens.color.mute)
                bad?.let { KText(it, tokens.type.captionSmall, tokens.color.blocked) }
            }
            if (session != null) IconGlyph(KamprIcons.shell, 12.dp, tokens.color.mute, Modifier.padding(start = 6.dp, top = 3.dp))
        }
    }
}

@Composable
private fun Elsewhere(text: String, ctx: HerdRowsCtx, onAll: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier.fillMaxWidth().height(ctx.look.row).action("$text, opens pull requests", onAll).padding(start = ctx.look.inset + MARK_ROOM, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DisableSelection {
            KText(text, tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f))
            IconGlyph(KamprIcons.chevronRight, 9.dp, tokens.color.mute)
        }
    }
}
