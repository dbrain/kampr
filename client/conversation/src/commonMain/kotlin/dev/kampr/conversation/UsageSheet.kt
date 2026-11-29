package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BottomSheet
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.Hint
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.SheetHeader
import dev.kampr.shared.ui.TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.dueWord
import dev.kampr.shared.util.parseIsoMillis
import dev.kampr.shared.util.usageAlert
import dev.kampr.shared.util.usageWord

// There only while a key pays or the provider is throttling, and what it means is one press away.
@Composable
fun UsageMark(alert: UsageAlert, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    val tone = if (alert.limited) Kampr.tokens.color.working else Kampr.tokens.color.dim
    Box(
        modifier.touchable(LocalTouch.current).width(TOUCH).action("${alert.says}. Show the usage", onOpen),
        contentAlignment = Alignment.Center,
    ) {
        IconGlyph(if (alert.limited) KamprIcons.warning else ConversationIcons.payment, 15.dp, tone)
        Hint(alert.says)
    }
}

@Composable
fun UsageSheet(pane: PaneState, breakpoint: Breakpoint, onDismiss: () -> Unit, now: Double) {
    val facts = pane.session
    val billing = facts?.billing
    val limits = pane.limits
    val rows = listOfNotNull(
        billing?.key?.let { "Key" to it },
        billing?.provider?.let { "Provider" to it },
        facts?.account?.let { "Account" to it },
        limits?.plan?.let { "Plan" to it },
        limits?.let(::usageWord)?.let { "Used" to it },
        limits?.resetsAt?.let { at -> "Resets" to (parseIsoMillis(at)?.let { dueWord(it, now) } ?: at) },
    )
    BottomSheet(breakpoint, onDismiss) {
        SheetHeader("Usage", usageAlert(billing), null, onDismiss)
        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            rows.forEach { (what, says) ->
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    KText(what, Kampr.tokens.type.meta, Kampr.tokens.color.dim, Modifier.width(72.dp))
                    KText(says, Kampr.tokens.type.meta, Kampr.tokens.color.text, Modifier.weight(1f))
                }
            }
        }
    }
}
