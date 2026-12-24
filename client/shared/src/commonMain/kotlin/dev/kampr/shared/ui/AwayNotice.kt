package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AwayBook
import dev.kampr.shared.theme.Kampr

class AwayOffer(val book: AwayBook, val onOpen: () -> Unit)

val LocalAwayOffer: ProvidableCompositionLocal<AwayOffer?> = staticCompositionLocalOf { null }

// One line above the herd for somebody who has come back to something, gone once it is taken or
// put away.
@Composable
fun AwayNotice(modifier: Modifier = Modifier) {
    val offer = LocalAwayOffer.current ?: return
    if (offer.book.back == null) return
    val news = offer.book.news()
    if (news == 0) return
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.md)
    Row(
        modifier.fillMaxWidth().background(tokens.color.accentSoft, shape).edge(tokens.card, shape),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        val said = if (news == 1) "1 agent has news" else "$news agents have news"
        KText(
            "$said · see what happened",
            tokens.type.caption,
            tokens.color.accentHi,
            Modifier.weight(1f).touchable(POINTER_TOUCH).action("While you were away, $said", offer.onOpen).padding(start = 13.dp, top = 9.dp, bottom = 9.dp),
        )
        GlyphAction(KamprIcons.cross, "Not now", tokens.color.dim, LANDSCAPE_TOUCH, chip = 20.dp, onClick = offer.book::dismiss)
    }
}

// Any touch is somebody here. It is read before anything under it and never consumed.
fun Modifier.noticed(onTouch: () -> Unit): Modifier = pointerInput(onTouch) {
    awaitPointerEventScope {
        while (true) {
            awaitPointerEvent(PointerEventPass.Initial)
            onTouch()
        }
    }
}
