package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.edge

// A command a screen long scrolls in its own box rather than pushing the answers off a phone.
private val COMMAND_CEILING = 120.dp

@Composable
internal fun PendingContext(context: String) {
    val tokens = Kampr.tokens
    val box = RoundedCornerShape(tokens.radii.sm)
    val scroll = rememberScrollState()
    Box(
        Modifier
            .fillMaxWidth()
            .background(tokens.color.surface, box)
            .edge(tokens.card, box)
            .heightIn(max = COMMAND_CEILING),
    ) {
        Box(Modifier.fillMaxWidth().verticalScroll(scroll).padding(horizontal = 10.dp, vertical = 8.dp)) {
            KText(
                context,
                tokens.code(tokens.type.caption),
                tokens.color.text,
                maxLines = Int.MAX_VALUE,
            )
        }
        MoreBelow(scroll, tokens.color.surface, Modifier.align(Alignment.BottomStart))
    }
}
