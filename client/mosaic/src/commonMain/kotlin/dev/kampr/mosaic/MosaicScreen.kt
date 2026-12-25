package dev.kampr.mosaic

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.TileNode
import dev.kampr.shared.model.gone
import dev.kampr.shared.model.leaves
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.outline
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.tileTree
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BottomEdgeHeldBelow
import dev.kampr.shared.ui.CommandHook
import dev.kampr.shared.ui.Icon
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.Mark
import dev.kampr.shared.ui.MarkShape
import dev.kampr.shared.ui.MenuRow
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.Pill
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.ui.Segmented
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.asHeading
import dev.kampr.shared.ui.edgeBottom
import dev.kampr.shared.ui.edgeTop
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.readingOrder
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.formatLatency

private val WAYS = listOf(Triple("left", -1, 0), Triple("right", 1, 0), Triple("up", 0, -1), Triple("down", 0, 1))

@Composable
fun MosaicScreen(
    store: KamprStore,
    mosaic: MosaicState,
    herd: Herd,
    surfaces: PaneSurfaces,
    onAdd: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    // The system's own strips are paid once, around the cells: their grounds run under them, and an
    // outermost cell's controls and last row do not.
    Box(modifier.fillMaxSize().background(tokens.color.bar).absolutePadding(left = safe.left, top = safe.top, right = safe.right, bottom = safe.bottom)) {
        Box(Modifier.fillMaxSize().background(tokens.color.line)) {
            CompositionLocalProvider(LocalSafeArea provides SafeArea.None) {
                if (mosaic.panes.isEmpty()) {
                    EmptyMosaic(onAdd)
                } else {
                    MosaicGrid(store, mosaic, herd, surfaces, onAdd)
                }
            }
        }
    }
}

@Composable
private fun MosaicGrid(store: KamprStore, mosaic: MosaicState, herd: Herd, surfaces: PaneSurfaces, onAdd: () -> Unit) {
    val nodes = herd.nodes.associateBy { it.id }
    val drag = remember { MosaicDrag() }
    for ((way, dx, dy) in WAYS) {
        CommandHook("mosaic.$way", mosaic.panes.size > 1) { mosaic.focused?.let { drag.beside(it, dx, dy) }?.let(mosaic::focus) }
    }
    val titles = { id: String -> herd.panes.firstOrNull { it.id == id }?.let(::paneTitle) ?: id.substringAfter('/') }
    val tab = remember(mosaic.panes, herd) { tabTree(mosaic.panes, herd) }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val shape = mosaicShape(mosaic.panes.size, maxWidth, mosaic.stacked)
        val tree = tab?.second ?: remember(shape, mosaic.panes) { shape.tree(mosaic.panes) }
        val place = tab?.let { (group, tree) -> tabPlace(group, tree.outline()) } ?: gridPlace(shape, mosaic.panes)
        SplitLayout(
            tree,
            ratio = { mosaic.splits.ratio(place, it) },
            onRatio = { path, ratio -> mosaic.divide(place, path, ratio) },
            title = titles,
            modifier = Modifier.fillMaxSize(),
        ) { paneId, moving ->
            val at = mosaic.panes.indexOf(paneId)
            val info = herd.panes.firstOrNull { it.id == paneId }
            MosaicCell(
                pane = store.pane(paneId),
                info = info,
                node = nodes[info?.nodeId ?: paneId.substringBefore('/')],
                focused = mosaic.focused == paneId,
                surfaces = surfaces,
                onFocus = { mosaic.focus(paneId) },
                onRemove = { mosaic.remove(paneId) },
                gone = herd.gone(paneId),
                drag = drag,
                place = "cell ${at + 1} of ${mosaic.panes.size}",
                onDrop = { onto -> mosaic.move(paneId, mosaic.panes.indexOf(onto)) },
                onMove = { delta -> mosaic.moveBy(paneId, delta) },
                moving = moving,
                view = mosaic.viewOf(paneId),
                onView = { mosaic.view(paneId, it) },
                menu = { close -> WallRows(mosaic, onAdd, close) },
            )
        }
    }
}

// The panes of one tab, exactly, are drawn as the tab is split; anything else the operator put
// together is a grid, because there is no tree to follow.
private fun tabTree(panes: List<String>, herd: Herd): Pair<String, TileNode>? {
    if (panes.size < 2) return null
    val infos = panes.map { id -> herd.panes.firstOrNull { it.id == id } ?: return null }
    val group = infos.first().tile?.group ?: return null
    if (infos.any { it.tile?.group != group }) return null
    val tree = tileTree(infos) ?: return null
    return (group to tree).takeIf { tree.leaves().toSet() == panes.toSet() }
}

// What is about the whole wall and not one pane of it, behind one control on the line of whichever
// cell has the focus. Looking at four panes changes nothing anywhere: four `observe` streams, and
// not one call that could reshape a pane. The count is what this client actually holds open.
@Composable
internal fun ColumnScope.WallRows(mosaic: MosaicState, onAdd: () -> Unit, close: () -> Unit) {
    val tokens = Kampr.tokens
    MenuRow("Add a pane…", {
        close()
        onAdd()
    }, KamprIcons.plus, label = "Add a pane to the mosaic", enabled = !mosaic.full)
    MenuRow(
        if (mosaic.saved) "Layout saved" else "Save this layout",
        {
            close()
            mosaic.save()
        },
        KamprIcons.keep,
        label = if (mosaic.saved) "This layout is saved on this device" else "Save this layout on this device",
        enabled = !mosaic.saved,
    )
    KText(
        "${mosaic.observers} watched · 0 panes reshaped",
        tokens.type.captionSmall,
        tokens.color.mute,
        Modifier.padding(horizontal = 20.dp, vertical = 8.dp).named("${mosaic.observers} observe streams open, no panes reshaped"),
    )
}

@Composable
private fun BarButton(icon: Icon?, text: String, tint: Color, onClick: () -> Unit, enabled: Boolean) {
    val tokens = Kampr.tokens
    val color = if (enabled) tint else tokens.color.mute
    val shape = RoundedCornerShape(tokens.radii.pill)
    Pill(
        Modifier.let { if (enabled) it.action(text, onClick, shape) else it },
        horizontal = 13.dp,
        vertical = 7.dp,
    ) {
        if (icon != null) IconGlyph(icon, 13.dp, color)
        KText(text, tokens.type.buttonSmall, color)
    }
}

@Composable
private fun EmptyMosaic(onAdd: () -> Unit) {
    val tokens = Kampr.tokens
    Box(Modifier.fillMaxSize().background(tokens.color.surface2), contentAlignment = Alignment.Center) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            KText("Nothing in the mosaic yet", tokens.type.paneTitle, tokens.color.dim, Modifier.asHeading())
            KText(
                "Up to $MAX_CELLS panes, from any session on any node in the herd.",
                tokens.type.caption,
                tokens.color.mute,
            )
            Box(Modifier.height(4.dp))
            BarButton(KamprIcons.plus, "Add pane", tokens.color.accent, onAdd, enabled = true)
        }
    }
}
