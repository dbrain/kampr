package dev.kampr.conversation.diff

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.GitBadge
import dev.kampr.conversation.foldIcon
import dev.kampr.conversation.rememberConversationPalette
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.Segmented
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.elidedMiddle
import dev.kampr.shared.ui.touchable

@Composable
fun CountWords(counts: DiffCounts, style: TextStyle = Kampr.tokens.type.micro) {
    val palette = rememberConversationPalette()
    if (counts.added > 0) KText("+${counts.added}", style, palette.added)
    if (counts.removed > 0) KText("−${counts.removed}", style, palette.removed)
}

// What heads one file's patch: its fold, what git calls the change, its path and its counts.
@Composable
fun DiffHeader(
    path: String,
    status: String?,
    counts: DiffCounts,
    modifier: Modifier = Modifier,
    open: Boolean = true,
    onFold: (() -> Unit)? = null,
    from: String? = null,
    onOpen: (() -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val tokens = Kampr.tokens
    val palette = rememberConversationPalette()
    val name = if (from == null) path else "$from → $path"
    val style = tokens.code(tokens.type.meta)
    var room by remember { mutableIntStateOf(0) }
    DisableSelection {
        Row(
            modifier.fillMaxWidth().background(palette.codeBar).padding(start = if (onFold == null) 11.dp else 2.dp, end = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            onFold?.let {
                GlyphTarget(
                    foldIcon(open),
                    if (open) "Fold the patch for $path" else "Show the patch for $path",
                    tokens.color.mute,
                    it,
                    target = LANDSCAPE_TOUCH,
                    glyph = 13.dp,
                )
            }
            status?.let { GitBadge(it) }
            val press = onOpen?.let { Modifier.touchable(LANDSCAPE_TOUCH).action("Open $path", it) } ?: Modifier
            KText(
                elidedMiddle(name, style, room),
                style,
                if (onOpen == null) tokens.color.dim else tokens.color.accent,
                Modifier.weight(1f).then(press).padding(vertical = 9.dp).onSizeChanged { room = it.width },
            )
            CountWords(counts)
            actions()
        }
    }
}

@Composable
fun LayoutChoice(split: Boolean, onChoose: (Boolean) -> Unit, modifier: Modifier = Modifier) {
    DisableSelection {
        Segmented(listOf("Unified", "Side by side"), if (split) 1 else 0, { onChoose(it == 1) }, modifier, what = "diff", compact = true)
    }
}
