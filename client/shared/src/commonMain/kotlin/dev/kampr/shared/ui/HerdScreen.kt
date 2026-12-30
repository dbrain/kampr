package dev.kampr.shared.ui

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Area
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.ListView
import dev.kampr.shared.model.NodeGroup
import dev.kampr.shared.model.TriageItem
import dev.kampr.shared.model.isAgents
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.tree
import dev.kampr.shared.theme.Kampr

@Composable
fun HerdPortrait(
    herd: Herd,
    connection: ConnectionStatus,
    now: () -> Double,
    localRtt: () -> Double?,
    onOpenPane: (String) -> Unit,
    onResync: () -> Unit = {},
    scroll: ScrollState = rememberScrollState(),
    modifier: Modifier = Modifier,
    folds: Folds = Folds(),
    onFold: OnFold = NO_FOLD,
    onArea: OnArea = NO_AREA,
    listing: HerdListing = HerdListing(),
    news: News? = null,
    onNews: () -> Unit = {},
) {
    val tokens = Kampr.tokens
    val listed = LocalHerdFilters.current.listed(herd)
    var machines by remember { mutableStateOf(false) }
    Box(modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().background(tokens.color.bg)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 16.dp, top = 8.dp, end = 12.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                HerdTitle(herd.nodes.count { it.isServing }, connection, tokens.type.screenTitle, TOUCH, Modifier.weight(1f, fill = false)) { machines = true }
                Joined {
                    PaletteAction(TOUCH)
                    MosaicAction(TOUCH)
                    NewAction(target = TOUCH)
                }
            }
            ViewSwitch(listing, herd.nodes.count { it.isServing }, 40.dp, Modifier.padding(horizontal = 12.dp, vertical = 8.dp))
            if (listing.view != ListView.Pulls) FilterLine(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 10.dp))
            val ctx = HerdRowsCtx(HerdLook.Portrait, now, localRtt, folds, onFold, onOpenPane, onArea = onArea, listing = listing.shown())
            HerdList(herd, listed, connection, ctx, scroll, Modifier.weight(1f), PaddingValues(horizontal = 6.dp))
            NewsSlot(news, 50.dp, false, onNews, Modifier.fillMaxWidth().edgeTop())
        }
        if (machines) NodeListSheet(herd.orderedNodes(), Breakpoint.Portrait, onResync) { machines = false }
    }
}

// The list under whichever header: what a dropped socket or a filter has to say, then one of the two
// views.
@Composable
private fun HerdList(
    herd: Herd,
    listed: Herd,
    connection: ConnectionStatus,
    ctx: HerdRowsCtx,
    scroll: ScrollState,
    modifier: Modifier,
    inset: PaddingValues,
) {
    val side = ctx.listing.pulls
    if (ctx.listing.view == ListView.Pulls && side != null) {
        SidePullsList(side, ctx, scroll, modifier, inset)
        return
    }
    val groups = listed.tree()
    if (groups.isEmpty()) {
        Box(modifier.fillMaxWidth().padding(horizontal = 24.dp), contentAlignment = Alignment.Center) {
            if (herd.nodes.isEmpty()) HerdEmpty(connection, compact = ctx.look != HerdLook.Portrait) else NothingMatches()
        }
        return
    }
    Column(modifier.verticalScroll(scroll).padding(inset)) {
        if (herd.stale) StaleHerdNote(connection, Modifier.padding(start = ctx.look.inset, top = 6.dp, bottom = 4.dp))
        if (ctx.listing.view == ListView.Sessions) {
            SessionSections(listed, ctx.listing, ctx)
            if (listed.panes.none { it.fleet == null } && listed.ended.isEmpty()) {
                if (herd.panes.isEmpty()) HerdEmpty(connection, compact = true, Modifier.padding(top = 24.dp)) else NothingMatches(Modifier.padding(ctx.look.inset))
            }
        } else {
            for (group in groups) MachineGroup(group, ctx)
        }
        Box(Modifier.height(12.dp))
    }
}

@Composable
private fun MachineGroup(group: NodeGroup, ctx: HerdRowsCtx) {
    NodeHeader(group, ctx, PaddingValues(start = ctx.look.inset, end = 2.dp, top = 8.dp, bottom = 3.dp))
    GroupBody(group, ctx)
}

@Composable
fun HerdLandscape(
    herd: Herd,
    connection: ConnectionStatus,
    now: () -> Double,
    localRtt: () -> Double?,
    onOpenPane: (String) -> Unit,
    onResync: () -> Unit = {},
    scroll: ScrollState = rememberScrollState(),
    modifier: Modifier = Modifier,
    folds: Folds = Folds(),
    onFold: OnFold = NO_FOLD,
    onArea: OnArea = NO_AREA,
    listing: HerdListing = HerdListing(),
    news: News? = null,
    onNews: () -> Unit = {},
) {
    val tokens = Kampr.tokens
    val listed = LocalHerdFilters.current.listed(herd)
    var machines by remember { mutableStateOf(false) }
    Box(modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().background(tokens.color.bg)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 18.dp, top = 6.dp, end = 18.dp, bottom = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                HerdTitle(herd.nodes.count { it.isServing }, connection, tokens.type.paneTitle, LANDSCAPE_TOUCH) { machines = true }
                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                    ViewSwitch(listing, herd.nodes.count { it.isServing }, LANDSCAPE_TOUCH, Modifier.widthIn(max = 320.dp))
                }
                Joined {
                    PaletteAction(LANDSCAPE_TOUCH)
                    MosaicAction(LANDSCAPE_TOUCH)
                    NewAction(target = LANDSCAPE_TOUCH)
                }
            }
            if (listing.view != ListView.Pulls) FilterLine(Modifier.padding(start = 18.dp, end = 18.dp, bottom = 6.dp))
            val ctx = HerdRowsCtx(HerdLook.Landscape, now, localRtt, folds, onFold, onOpenPane, onArea = onArea, listing = listing.shown())
            val groups = listed.tree()
            if (listing.view != ListView.Machines || groups.isEmpty()) {
                HerdList(herd, listed, connection, ctx, scroll, Modifier.weight(1f), PaddingValues(horizontal = 10.dp))
            } else {
                if (herd.stale) StaleHerdNote(connection, Modifier.padding(start = 18.dp, end = 18.dp, bottom = 6.dp))
                BoxWithConstraints(Modifier.weight(1f)) {
                    val plan = columnPlan(maxWidth - 20.dp, COLUMN_GAP, wanted = groups.size)
                    Row(
                        Modifier.fillMaxWidth().verticalScroll(scroll).padding(horizontal = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(COLUMN_GAP, Alignment.CenterHorizontally),
                    ) {
                        for (column in groups.balancedColumns(plan.count, folds)) {
                            Column(Modifier.width(plan.width)) { for (group in column) MachineGroup(group, ctx) }
                        }
                    }
                }
            }
            NewsSlot(news, LANDSCAPE_TOUCH, false, onNews, Modifier.fillMaxWidth().edgeTop())
        }
        if (machines) NodeListSheet(herd.orderedNodes(), Breakpoint.Landscape, onResync) { machines = false }
    }
}

private val COLUMN_GAP = 10.dp

private fun List<NodeGroup>.balancedColumns(count: Int, folds: Folds): List<List<NodeGroup>> {
    val columns = List(count) { mutableListOf<NodeGroup>() }
    val heights = IntArray(count)
    for (group in this) {
        val shortest = heights.indices.minBy { heights[it] }
        columns[shortest] += group
        heights[shortest] += group.rows(folds)
    }
    return columns
}

private fun NodeGroup.rows(folds: Folds): Int {
    val listed = when (folds.area(this)) {
        Area.Terminals -> terminals.size
        Area.Containers -> node.containers.size
        Area.Background -> background.count { !it.isAgents } + agents.sumOf { 1 + if (folds.open(node.id, it.fold)) it.runs.size else 0 }
    }
    return listed + 1 + children.sumOf { it.rows(folds) }
}

@Composable
fun HerdSidebar(
    herd: Herd,
    connection: ConnectionStatus,
    now: () -> Double,
    localRtt: () -> Double?,
    activePaneId: String?,
    deviceName: String,
    deviceDetail: String,
    onOpenPane: (String) -> Unit,
    onSettings: () -> Unit,
    onResync: () -> Unit = {},
    collapsed: Boolean = false,
    onCollapsed: (Boolean) -> Unit = {},
    scroll: ScrollState = rememberScrollState(),
    modifier: Modifier = Modifier,
    folds: Folds = Folds(),
    onFold: OnFold = NO_FOLD,
    onArea: OnArea = NO_AREA,
    listing: HerdListing = HerdListing(),
    news: News? = null,
    onNews: () -> Unit = {},
    newsOpen: Boolean = false,
) {
    val tokens = Kampr.tokens
    Box(modifier.width(if (collapsed) RAIL_WIDTH else SIDEBAR_WIDTH).fillMaxHeight().readingOrder(-1f)) {
        if (collapsed) {
            HerdRail(
                herd = herd,
                connection = connection,
                now = now,
                activePaneId = activePaneId,
                deviceName = deviceName,
                deviceDetail = deviceDetail,
                onOpenPane = onOpenPane,
                onSettings = onSettings,
                folds = folds,
                onFold = onFold,
                listing = listing,
                news = news,
                onNews = onNews,
                newsOpen = newsOpen,
            )
        } else {
            val listed = LocalHerdFilters.current.listed(herd)
            var machines by remember { mutableStateOf(false) }
            Column(
                Modifier
                    .fillMaxSize()
                    .background(tokens.color.bar)
                    .edgeEnd(),
            ) {
                Row(
                    Modifier.fillMaxWidth().padding(start = 12.dp, top = 10.dp, end = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    HerdTitle(herd.nodes.count { it.isServing }, connection, tokens.type.paneTitle, HEADER, Modifier.weight(1f, fill = false)) { machines = true }
                    Joined {
                        PaletteAction(HEADER)
                        MosaicAction(HEADER)
                        FleetAction(HEADER)
                        NewAction(target = HEADER)
                    }
                }
                ViewSwitch(listing, herd.nodes.count { it.isServing }, HEADER, Modifier.padding(horizontal = 8.dp, vertical = 8.dp))
                if (listing.view != ListView.Pulls) FilterLine(Modifier.padding(start = 14.dp, end = 14.dp, bottom = 8.dp))
                val ctx = HerdRowsCtx(HerdLook.Sidebar, now, localRtt, folds, onFold, onOpenPane, activePaneId, onArea, listing.shown())
                HerdList(herd, listed, connection, ctx, scroll, Modifier.weight(1f), PaddingValues(horizontal = 6.dp))
                Row(Modifier.fillMaxWidth().edgeTop().padding(bottom = LocalSafeArea.current.bottom).height(SLOT), verticalAlignment = Alignment.CenterVertically) {
                    NewsSlot(news, SLOT, newsOpen, onNews, Modifier.weight(1f))
                    SettingsAction("Settings — $deviceName, $deviceDetail", SLOT, onSettings)
                }
            }
            if (machines) NodeListSheet(herd.orderedNodes(), Breakpoint.Desktop, onResync) { machines = false }
        }
        SidebarHandle(collapsed, onCollapsed)
    }
}

private val HEADER = 30.dp
private val SLOT = 46.dp

val SIDEBAR_WIDTH: Dp = 296.dp
