package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.DiffCounts
import dev.kampr.conversation.diff.DiffHeader
import dev.kampr.conversation.diff.UnifiedRow
import dev.kampr.conversation.diff.countsOf
import dev.kampr.conversation.diff.parsePatch
import dev.kampr.conversation.diff.rememberDiffLook
import dev.kampr.conversation.syntax.langOf
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.Surface
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.BlockCut

// Every row of a card is composed whether or not it is on the screen.
private const val MOST_ROWS = 400

// What the whole of a cut patch changes, which what was sent of it is too little to count.
internal fun BlockCut?.counts(): DiffCounts? = this?.takeUnless { it.whole }?.let { cut ->
    DiffCounts(cut.added ?: return null, cut.removed ?: return null)
}

@Composable
fun DiffCard(
    path: String?,
    text: String,
    query: String,
    modifier: Modifier = Modifier,
    attachments: AttachmentStore = rememberAttachmentStore(""),
    cut: BlockCut? = null,
) {
    val tokens = Kampr.tokens
    val palette = rememberConversationPalette()
    val rows = remember(text) { parsePatch(text) }
    val counts = remember(rows, cut) { cut.counts() ?: countsOf(rows) }
    val look = rememberDiffLook(rows, path?.let(::langOf), query)
    val scroll = rememberScrollState()
    var open by rememberSaveable { mutableStateOf(true) }
    var most by rememberSaveable { mutableStateOf(MOST_ROWS) }
    val shown = open || query.isNotEmpty()
    val loading = if (shown) fetchWhole(cut) else null

    Surface(modifier.fitContent(), background = palette.codeGround, radius = tokens.radii.md) {
        Column {
            DiffHeader(path?.substringAfterLast('/') ?: "diff", null, counts, open = open, onFold = { open = !open }) {
                CopyGlyph(text, "patch", Modifier.offset(x = 8.dp))
            }
            // A fold hides what a search has found in it, so a search holds it open.
            if (shown) {
                Box(Modifier.fillMaxWidth().height(1.dp).background(palette.rule))
                Column(Modifier.fillMaxWidth().horizontalScroll(scroll).width(IntrinsicSize.Max)) {
                    for (row in if (query.isEmpty()) rows.take(most) else rows) UnifiedRow(row, look, wrap = false)
                }
                loading?.let { KText(it, tokens.type.caption, tokens.color.mute, Modifier.padding(horizontal = 8.dp, vertical = 6.dp)) }
                val left = rows.size - most
                if (left > 0 && query.isEmpty()) {
                    KText(
                        "Show more · $left lines left",
                        tokens.type.caption,
                        tokens.color.accent,
                        Modifier.touchable(LANDSCAPE_TOUCH).action("Show more of this patch, $left lines left", { most += MOST_ROWS })
                            .padding(horizontal = 8.dp, vertical = 6.dp),
                    )
                }
            }
            // The patch says what changed; the file says what it changed *into*, and the node is
            // on the machine the path is on.
            path?.let {
                Box(Modifier.fillMaxWidth().height(1.dp).background(palette.rule))
                FileAffordance(it, attachments)
            }
        }
    }
}
