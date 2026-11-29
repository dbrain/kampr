package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Hint
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.usageAlert
import kotlinx.coroutines.delay

// A setting on the composer itself: what it is set to, and the control the sheet opens on.
@Immutable
data class ComposerChip(val control: String?, val says: String, val label: String, val loose: Boolean = false)

@Immutable
data class UsageAlert(val says: String, val limited: Boolean)

@Immutable
data class ComposerTools(
    val permission: ComposerChip?,
    val session: ComposerChip?,
    val facts: String?,
    val usage: UsageAlert? = null,
)

private val PERMISSION_CONTROLS = listOf("permissions", "permission", "mode")

// The settings that let an agent act without asking, in the words the sources use for them.
private val LOOSE = setOf("bypasspermissions", "acceptedits", "dontask", "auto", "yolo", "never", "full", "fullauto", "fullaccess", "dangerfullaccess")

private fun loose(value: String): Boolean = value.lowercase().filter { it.isLetter() } in LOOSE

fun toolsOf(pane: PaneState, now: Double): ComposerTools? {
    val permission = PERMISSION_CONTROLS
        .firstNotNullOfOrNull { id -> pane.controls.firstOrNull { it.id == id && controlValueWord(it) != null } }
        ?.let {
            val says = controlValueWord(it).orEmpty()
            ComposerChip(it.id, says, it.label, loose(valueWord(it.value).orEmpty()))
        }
    val facts = factsOf(pane, now)
    val model = pane.controls.firstOrNull { it.id == "model" }
    val named = facts?.model ?: model?.let(::controlValueWord)
    val session = if (named == null && facts == null && pane.controls.isEmpty() && pane.actions.isEmpty() && pane.tasks.isEmpty()) {
        null
    } else {
        ComposerChip(model?.id, named ?: "Session", "Model")
    }
    val billing = pane.session?.billing
    val usage = usageAlert(billing)?.let { UsageAlert(it, billing?.rateLimited == true) }
    return if (permission == null && session == null && facts == null && usage == null) null else ComposerTools(permission, session, facts?.rest, usage)
}

@Composable
fun PermissionChip(chip: ComposerChip, onOpen: (String?) -> Unit, modifier: Modifier = Modifier) {
    val tone = if (chip.loose) Kampr.tokens.color.working else Kampr.tokens.color.dim
    Row(
        modifier
            .touchable(LocalTouch.current)
            .action(if (chip.loose) "${chip.label}, ${chip.says}, acts without asking. Change it" else "${chip.label}, ${chip.says}. Change it", { onOpen(chip.control) })
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        IconGlyph(if (chip.loose) ConversationIcons.shieldLoud else ConversationIcons.shield, 14.dp, tone)
        KText(chip.says, Kampr.tokens.type.captionSmall, tone, Modifier.weight(1f, fill = false), maxLines = 1)
        IconGlyph(ConversationIcons.chevronDown, 10.dp, tone)
    }
}

@Composable
fun SessionChip(chip: ComposerChip, onOpen: (String?) -> Unit, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    Row(
        modifier
            .touchable(LocalTouch.current)
            .action(if (chip.says == "Session") "Open the session details" else "${chip.says}. Open the session details", { onOpen(chip.control) })
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.End),
    ) {
        KText(chip.says, tokens.type.captionSmall, tokens.color.dim, Modifier.weight(1f, fill = false), maxLines = 1)
        IconGlyph(ConversationIcons.chevronDown, 10.dp, tokens.color.mute)
    }
}

// What a send does while a turn runs: waits behind it, or goes into it.
enum class MidTurn { Queued, Joined }

// Drawn smaller than the press it takes, so it sits in the card rather than filling its corner.
private val ROUND = 36.dp

@Composable
private fun Round(
    label: String,
    onPress: () -> Unit,
    fill: Color,
    hint: String,
    enabled: Boolean,
    state: String?,
    content: @Composable RowScope.() -> Unit,
) {
    val shape = RoundedCornerShape(Kampr.tokens.radii.pill)
    Box(
        Modifier.defaultMinSize(minWidth = TOUCH).height(TOUCH).action(label, onPress, shape, enabled = enabled, state = state),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            Modifier.defaultMinSize(minWidth = ROUND).height(ROUND).background(fill, shape),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
            content = content,
        )
        Hint(hint)
    }
}

// The one filled control: what a press of it does is the word on it, where that is not a send.
@Composable
fun SendButton(label: String, word: String?, onPress: () -> Unit, enabled: Boolean, state: String?) {
    val tokens = Kampr.tokens
    val ink = if (enabled) tokens.color.onAccent else tokens.color.mute
    Round(label, onPress, if (enabled) tokens.color.accent else tokens.color.raise, label, enabled, state) {
        if (word != null) KText(word, tokens.type.buttonSmall, ink, Modifier.padding(start = 12.dp))
        IconGlyph(ConversationIcons.send, 17.dp, ink, if (word != null) Modifier.padding(end = 9.dp) else Modifier)
    }
}

@Composable
fun SendNowButton(onPress: () -> Unit, enabled: Boolean, state: String?) {
    val tokens = Kampr.tokens
    Round("Send this reply now, steering the running turn", onPress, tokens.color.surface, "Send now", enabled, state) {
        KText("Now", tokens.type.buttonSmall, if (enabled) tokens.color.text else tokens.color.mute, Modifier.padding(horizontal = 8.dp))
    }
}

// Loud only while it stands in the send's place: beside a send it is the lesser of the two.
@Composable
fun StopButton(onStop: () -> Unit, loud: Boolean, enabled: Boolean, state: String?) {
    val tokens = Kampr.tokens
    var pressed by remember { mutableStateOf(false) }
    LaunchedEffect(pressed) {
        if (pressed) {
            delay(STOPPING_FOR)
            pressed = false
        }
    }
    val live = enabled && !pressed
    Round(
        "Stop the running turn",
        {
            pressed = true
            onStop()
        },
        if (loud && live) tokens.color.text else tokens.color.raise,
        "Stop",
        live,
        if (pressed) "stopping" else state,
    ) {
        Box(
            Modifier.size(11.dp).background(
                when {
                    !live -> tokens.color.mute
                    loud -> tokens.color.bg
                    else -> tokens.color.text
                },
                RoundedCornerShape(tokens.radii.sm / 3),
            ),
        )
    }
}

// A stop is taken at the harness's next step, and a second one sent meanwhile is another interrupt.
private const val STOPPING_FOR = 3000L
