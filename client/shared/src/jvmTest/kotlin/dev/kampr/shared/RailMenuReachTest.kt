package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.HerdRail
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.ManageIo
import dev.kampr.shared.ui.MenuAnchor
import dev.kampr.shared.ui.RAIL_WIDTH
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import kotlin.test.Test
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

private val NODE = NodeInfo(id = "01JNODE", name = "comingclean", kind = "local", online = true)

private val RAIL_PANE = PaneInfo(
    id = "01JNODE/w1:p1",
    nodeId = "01JNODE",
    workspaceId = "01JNODE/w1",
    workspace = "kampr",
    tab = "1",
    cwd = "/home/dbrain/dev/kampr",
    agent = "claude",
    agentStatus = "working",
    cols = 94,
    rows = 40,
)

private val HERD = Herd(nodes = listOf(NODE), panes = listOf(RAIL_PANE), known = true)

private object CanManage : ManageIo {
    override val enabled = true
    override fun openNew(paneId: String?) = Unit
    override fun openActions(paneId: String) = Unit
    override fun openMenu(paneId: String, at: MenuAnchor?) = Unit
}

@androidx.compose.runtime.Composable
private fun Rail(connection: ConnectionStatus = ConnectionStatus.Live("full")) {
    CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalManage provides CanManage) {
        Box(Modifier.size(RAIL_WIDTH, 700.dp)) {
            HerdRail(HERD, connection, now = { 0.0 }, activePaneId = null, deviceName = "this phone", deviceDetail = "paired", {}, {}, {})
        }
    }
}

// The sigil measured on its own terms. Inside the rail the text node is stretched to the tile it
// is centred in, so its bounds there say nothing about how much width the two characters need.
@androidx.compose.runtime.Composable
private fun Sigil() {
    CompositionLocalProvider(LocalTokens provides phoneTokens()) {
        Box(Modifier.width(IntrinsicSize.Min)) {
            KText("K1", Kampr.tokens.type.pill, Kampr.tokens.color.text)
        }
    }
}

// The rail is 56 dp wide and a tile is inset 5 dp each side, so it is 46 x 44 dp around a sigil of
// 16 dp of ink. The smallest honest target is LANDSCAPE_TOUCH, which leaves 10 dp for that sigil, and
// a glyph laid over it would take the middle of the tile's own press. So a tile reaches its menu the
// way every row does, by a right-click or a long press, and carries no glyph.
@OptIn(ExperimentalTestApi::class)
private fun sigilInk(): Dp {
    var ink = 0.dp
    runComposeUiTest {
        setContent { Sigil() }
        ink = onNodeWithText("K1").getUnclippedBoundsInRoot().width
    }
    return ink
}

@OptIn(ExperimentalTestApi::class)
class RailMenuReachTest {
    @Test
    fun aRailTileHasNoRoomForTheMenuGlyphBesideTheOnlyThingThatNamesThePane() = runComposeUiTest {
        setContent { Rail() }
        val tile = onNodeWithContentDescription("Open ", substring = true).getUnclippedBoundsInRoot()
        assertTrue(
            tile.width - LANDSCAPE_TOUCH < sigilInk(),
            "a ${tile.width} tile now leaves ${tile.width - LANDSCAPE_TOUCH} beside a " +
                "$LANDSCAPE_TOUCH glyph, which is more than the ${sigilInk()} the sigil needs — the " +
                "rail has room for the menu glyph now, so give it one",
        )
        assertTrue(tile.height <= 44.dp, "the tile grew to ${tile.height}")
    }

    @Test
    fun aRailTileReachesItsMenuByLongPressAndTheRailExpands() = runComposeUiTest {
        setContent { Rail() }
        val tile = onNodeWithContentDescription("Open ", substring = true).fetchSemanticsNode()
        assertNotNull(
            tile.config.getOrNull(SemanticsActions.OnLongClick),
            "the rail tile's only reader-reachable way into the pane menu is gone",
        )
        onNodeWithContentDescription("Expand the sidebar").assertExists()
    }
}
