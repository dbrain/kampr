package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.isNative
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.SplitDirection
import dev.kampr.shared.wire.isHeadlessClaude
import dev.kampr.shared.wire.isMuffit

internal fun movableBeside(pane: PaneInfo, panes: List<PaneInfo>): List<PaneInfo> = panes.filter {
    it.nodeId == pane.nodeId && it.id != pane.id && it.isNative && !it.isMuffit && !it.isHeadlessClaude && it.exited == null
}

@Composable
internal fun ColumnScope.BesidePage(
    name: String,
    sessions: List<PaneInfo>,
    compact: Boolean,
    onBack: () -> Unit,
    onDismiss: () -> Unit,
    onPick: (beside: String, direction: SplitDirection) -> Unit,
) {
    var direction by remember { mutableStateOf(SplitDirection.Right) }
    SheetHeader("Move beside", name, onBack, onDismiss, compact, dismiss = "Close without moving anything")
    Segmented(
        listOf("Right of it", "Below it"),
        direction.ordinal,
        { direction = SplitDirection.entries[it] },
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp),
    )
    Column(
        Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        for (session in sessions) {
            val title = paneTitle(session)
            SheetCard(
                icon = KamprIcons.shell,
                iconTint = null,
                title = title,
                subtitle = listOfNotNull(session.workspace, session.cwd).joinToString(" · "),
                compact = true,
                onClick = { onPick(session.id, direction) },
                label = "Move beside $title",
            )
        }
    }
}
