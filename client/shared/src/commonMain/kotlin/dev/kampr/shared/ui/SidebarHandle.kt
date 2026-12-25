package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr

private val WIDE = 14.dp
private val TALL = 48.dp

// Inside the edge and not across it: a terminal's first column starts where the sidebar ends.
@Composable
internal fun BoxScope.SidebarHandle(collapsed: Boolean, onCollapsed: (Boolean) -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(WIDE / 2)
    val pointer = remember { MutableInteractionSource() }
    val hovered by pointer.collectIsHoveredAsState()
    val label = if (collapsed) "Expand the sidebar" else "Collapse the sidebar"
    Box(
        Modifier
            .align(Alignment.CenterEnd)
            .padding(end = 2.dp)
            .size(WIDE, TALL)
            .background(tokens.color.raise, shape)
            .edge(tokens.chrome, shape)
            .hoverable(pointer)
            .action(label, { onCollapsed(!collapsed) }, shape),
        contentAlignment = Alignment.Center,
    ) {
        IconGlyph(if (collapsed) KamprIcons.chevronRight else KamprIcons.chevronLeft, 11.dp, if (hovered) tokens.color.text else tokens.color.dim)
        Hint(label)
    }
}
