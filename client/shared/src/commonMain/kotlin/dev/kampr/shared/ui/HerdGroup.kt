package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Area
import dev.kampr.shared.model.Fold
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.NodeGroup
import dev.kampr.shared.model.isAgents
import dev.kampr.shared.model.sections
import dev.kampr.shared.model.strayChildren
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.PaneInfo

// How the list is drawn on each of the three herd layouts: the same rows, as tall as what presses them.
enum class HerdLook(val row: Dp, val gap: Dp, val inset: Dp, val headingTop: Dp, val headingBottom: Dp, val control: Dp, val controlWidth: Dp) {
    Portrait(46.dp, 0.dp, 10.dp, 6.dp, 2.dp, HEADING_TOUCH, HEADING_WIDTH),
    Landscape(42.dp, 0.dp, 10.dp, 6.dp, 2.dp, HEADING_TOUCH, HEADING_WIDTH),
    Sidebar(30.dp, 0.dp, 10.dp, 8.dp, 2.dp, POINTER_TOUCH, POINTER_TOUCH),
}

// Five controls share a machine's line with its name on a 360 dp phone, so each is under TOUCH.
private val HEADING_TOUCH: Dp = 40.dp
private val HEADING_WIDTH: Dp = 36.dp

typealias OnFold = (node: String, fold: Fold, open: Boolean) -> Unit

val NO_FOLD: OnFold = { _, _, _ -> }

typealias OnArea = (node: String, area: Area) -> Unit

val NO_AREA: OnArea = { _, _ -> }

// Everything a herd row needs that is not the machine itself, passed down as one value so the
// nesting below a container does not grow a parameter per level.
class HerdRowsCtx(
    val look: HerdLook,
    // Read where an age or a ping is drawn, never above it: the clock ticks every twenty seconds and
    // the ping every ten, and a value here recomposed every row of every machine for each.
    val now: () -> Double,
    val localRtt: () -> Double?,
    val folds: Folds,
    val onFold: OnFold,
    val onOpenPane: (String) -> Unit,
    val activePaneId: String? = null,
    val onArea: OnArea = NO_AREA,
    val listing: HerdListing = HerdListing(),
)

@Composable
fun GroupBody(group: NodeGroup, ctx: HerdRowsCtx, modifier: Modifier = Modifier) {
    val look = ctx.look
    val tokens = Kampr.tokens
    val area = ctx.folds.area(group)
    Column(modifier, verticalArrangement = Arrangement.spacedBy(look.gap)) {
        ResumeAfterReboot(group.node, ctx)
        when (area) {
            Area.Terminals -> {
                if (group.panes.isEmpty() && group.node.containers.isEmpty() && group.children.isEmpty()) {
                    NodeQuiet(group.node, Modifier.padding(start = look.inset, bottom = 4.dp))
                } else if (group.terminals.isEmpty()) {
                    KText("no terminals here", tokens.type.captionSmall, tokens.color.mute, Modifier.padding(start = look.inset, bottom = 2.dp))
                }
                val quiet = group.quiet(ctx)
                for (section in group.sections) {
                    val shown = section.panes.filterNot { it in quiet }
                    if (shown.isEmpty()) continue
                    section.heading?.let {
                        WorkspaceHeading(it, Modifier.padding(start = look.inset, top = look.headingTop, bottom = look.headingBottom))
                    }
                    for (pane in shown) PaneItem(pane, ctx)
                }
                if (quiet.isNotEmpty()) {
                    val open = ctx.folds.open(group.node.id, Fold.Quiet)
                    QuietFold("Quiet", quiet.size, agesOf(quiet, ctx.now()), open, ctx) { ctx.onFold(group.node.id, Fold.Quiet, !open) }
                    if (open) for (pane in quiet) PaneItem(pane, ctx)
                }
            }

            Area.Containers -> ContainerSection(group, ctx)

            Area.Background -> {
                for (pane in group.background.filterNot { it.isAgents }) PaneItem(pane, ctx)
                for (agent in group.agents) AgentSection(group.node.id, agent, ctx)
            }
        }
        // The terminals area is the host's whole reach, so every adopted node's rows come with it;
        // the other areas keep only the strays, the ones whose container row is gone.
        val children = if (area == Area.Terminals) group.children else group.strayChildren
        for (child in children) Nested(look.gap) { ChildNode(child, ctx) }
    }
}

// A machine's quiet sessions, where there are enough of them for a fold to save anything. The one on
// screen is never folded away, and a filter's matches are not either.
@Composable
fun NodeGroup.quiet(ctx: HerdRowsCtx): List<PaneInfo> {
    if (LocalHerdFilters.current.filters.any || ctx.listing.sections.onlyQuiet) return emptyList()
    val ids = ctx.listing.sections.quiet.toSet()
    return terminals.filter { it.id in ids && it.id != ctx.activePaneId }.takeIf { it.size > 1 }.orEmpty()
}

@Composable
fun PaneItem(pane: PaneInfo, ctx: HerdRowsCtx, place: String? = folderOf(pane)) {
    PaneRow(pane, ctx.now(), pane.id == ctx.activePaneId, place, ctx.listing.heat(pane.id), ctx.look.row) { ctx.onOpenPane(pane.id) }
}

@Composable
fun ChildNode(child: NodeGroup, ctx: HerdRowsCtx) {
    Column(verticalArrangement = Arrangement.spacedBy(ctx.look.gap)) {
        NodeHeader(child, ctx, PaddingValues(start = ctx.look.inset, end = 0.dp, top = 4.dp, bottom = 2.dp))
        GroupBody(child, ctx)
    }
}

// One level down: 8 dp and a hairline, never more, so a nested title keeps its width.
@Composable
fun Nested(gap: Dp, content: @Composable ColumnScope.() -> Unit) {
    val line = Kampr.tokens.color.line
    Column(
        Modifier
            .fillMaxWidth()
            .drawBehind { drawLine(line, Offset(0.5f, 0f), Offset(0.5f, size.height), 1f) }
            .padding(start = NEST),
        verticalArrangement = Arrangement.spacedBy(gap),
        content = content,
    )
}

val NEST: Dp = 8.dp
