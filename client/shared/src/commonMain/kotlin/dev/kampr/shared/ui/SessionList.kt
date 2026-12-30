package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Heat
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.ListView
import dev.kampr.shared.model.Sections
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.relativeTime
import dev.kampr.shared.wire.PaneInfo

// Which of the list's two views is up, and what the sections and the marks go by (docs/36 §2).
class HerdListing(
    val view: ListView = ListView.Machines,
    val sections: Sections = Sections(),
    val heat: (String) -> Heat = { Heat.Recent },
    val quietOpen: Boolean = false,
    val onView: (ListView) -> Unit = {},
    val onQuiet: (Boolean) -> Unit = {},
    // Null where they are not listed beside the other two.
    val pulls: SidePulls? = null,
)

// A filter that hides what it matched under a fold has found nothing.
@Composable
fun HerdListing.shown(): HerdListing = if (LocalHerdFilters.current.filters.any || sections.onlyQuiet) HerdListing(view, sections, heat, true, onView, onQuiet, pulls) else this

@Composable
fun ViewSwitch(listing: HerdListing, machines: Int, height: Dp, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    Joined(modifier.fillMaxWidth()) {
        ViewCell("Sessions", null, listing.view == ListView.Sessions, height, Modifier.weight(1f)) { listing.onView(ListView.Sessions) }
        ViewCell("Machines", machines, listing.view == ListView.Machines, height, Modifier.weight(1f)) { listing.onView(ListView.Machines) }
        listing.pulls?.let { side ->
            val news = side.pulls.prs.count { it.loud }.takeIf { it > 0 }
            val spoken = listOfNotNull("List pull requests", news?.let { "$it waiting on you" }).joinToString(", ")
            ViewCell("PRs", news, listing.view == ListView.Pulls, height, Modifier.weight(1f), spoken, tokens.color.blocked) { listing.onView(ListView.Pulls) }
        }
    }
}

@Composable
private fun ViewCell(
    text: String,
    count: Int?,
    active: Boolean,
    height: Dp,
    modifier: Modifier,
    spoken: String = "List by ${text.lowercase()}",
    counted: Color = Kampr.tokens.color.mute,
    onPick: () -> Unit,
) {
    val tokens = Kampr.tokens
    Row(
        modifier
            .height(height)
            .background(tokens.picked(active))
            .action(spoken, onPick, RectangleShape, role = Role.Tab, selected = active),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
    ) {
        DisableSelection {
            KText(text, tokens.type.buttonSmall, if (active) tokens.color.text else tokens.color.dim)
            count?.let { KText("$it", tokens.type.micro, counted) }
        }
    }
}

// Every session once, by when it was last looked at. `listed` is the herd after the filters, whose
// ended sessions stand with the quiet ones.
@Composable
fun SessionSections(listed: Herd, listing: HerdListing, ctx: HerdRowsCtx, modifier: Modifier = Modifier) {
    val panes = listed.panes.associateBy { it.id }
    val machines = listed.nodes.associate { it.id to it.name }
    val sections = listing.sections
    val quiet = sections.quiet.mapNotNull(panes::get) + listed.ended

    @Composable
    fun row(pane: PaneInfo) = PaneItem(pane, ctx, machines[pane.nodeId])

    @Composable
    fun section(title: String, rows: List<PaneInfo>) {
        if (rows.isEmpty()) return
        SectionTitle(title, Modifier.padding(start = ctx.look.inset))
        for (pane in rows) row(pane)
    }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(ctx.look.gap)) {
        section("Regulars", sections.regulars.mapNotNull(panes::get))
        section("Moved since you looked", sections.moved.mapNotNull(panes::get))
        if (quiet.isNotEmpty()) {
            Box(Modifier.height(8.dp))
            QuietFold("Gone quiet", quiet.size, null, listing.quietOpen, ctx) { listing.onQuiet(!listing.quietOpen) }
            for (pane in if (listing.quietOpen) quiet else quiet.filter { it.id == ctx.activePaneId }) row(pane)
        }
        for (node in listed.orderedNodes()) ResumeAfterReboot(node, ctx, node.name)
    }
}

@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    KText(text, tokens.type.captionSmall.copy(fontWeight = tokens.label.weight), tokens.color.mute, modifier.padding(top = 12.dp, bottom = 5.dp).asHeading())
}

@Composable
fun QuietFold(title: String, count: Int, ages: String?, open: Boolean, ctx: HerdRowsCtx, onToggle: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier
            .fillMaxWidth()
            .height(ctx.look.row)
            .action("$title, $count", onToggle, state = if (open) "expanded" else "collapsed")
            .padding(start = ctx.look.inset, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        DisableSelection {
            IconGlyph(if (open) KamprIcons.chevronDown else KamprIcons.chevronRight, 9.dp, tokens.color.mute)
            KText(title, tokens.type.captionSmall.copy(fontWeight = tokens.label.weight), tokens.color.mute)
            KText("$count", tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f))
            ages?.let { KText(it, tokens.type.micro, tokens.color.mute) }
        }
    }
}

fun agesOf(panes: List<PaneInfo>, now: Double): String? {
    val stamps = panes.mapNotNull { it.updatedAt }.sorted()
    if (stamps.isEmpty()) return null
    val newest = relativeTime(stamps.last(), now)
    val oldest = relativeTime(stamps.first(), now)
    return if (newest == oldest) newest else "$newest to $oldest"
}
