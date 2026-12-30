package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AutoNames
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.model.acts
import dev.kampr.shared.model.outcomeWord
import dev.kampr.shared.model.summary
import dev.kampr.shared.model.togetherWord
import dev.kampr.shared.model.whyWord
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.dayFace
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.util.localOffsetMillis
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.AutoLogged
import dev.kampr.shared.wire.AutoQueued
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoStarter
import dev.kampr.shared.wire.AutoWaiting
import dev.kampr.shared.wire.Autos

@Composable
internal fun RuleRow(rule: AutoRule, autos: Autos, names: AutoNames, now: Double, book: AutosBook, onEdit: () -> Unit, onNow: (() -> Unit)? = null) {
    val tokens = Kampr.tokens
    val name = plainText(rule.name)
    val summary = rule.summary(autos, names)
    PageRow {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.weight(1f)) {
                if (book.changes) {
                    Toggle(rule.enabled, name, summary) { book.turn(rule, it) }
                } else {
                    Words(if (rule.enabled) name else "$name · off", summary, lines = 4)
                }
            }
            if (book.changes) GlyphTarget(KamprIcons.pencil, "Edit $name", tokens.color.dim, onEdit)
        }
        val limits = listOfNotNull("Just once".takeIf { rule.once }, rule.until?.let { "until ${faceOf(it, now)}" }, rule.togetherWord()?.takeIf { rule.acts }).joinToString(", ")
        if (limits.isNotEmpty()) KText(limits, tokens.type.captionSmall, tokens.color.mute)
        if (onNow != null) QuietAction("Run now", onNow, enabled = rule.id !in book.working, label = "Run $name now")
    }
}

@Composable
internal fun StarterRow(starter: AutoStarter, detail: String, onPick: () -> Unit) {
    val label = plainText(starter.label)
    NavRow(KamprIcons.bolt, label, detail, "Begin with: $label", onPick)
}

@Composable
private fun PendingWords(title: String, name: String, facts: List<String>, url: String?, onUrl: (String) -> Unit) {
    val page = url?.let(::httpsUrl)
    val shown = plainText(title).ifEmpty { name }
    Column(if (page == null) Modifier else Modifier.touchable().action("Open $shown", { onUrl(page) })) {
        Words(shown, facts.filter { it.isNotEmpty() }.joinToString(" · "), lines = 4)
    }
}

// What goes by itself once it can, unless somebody says otherwise first.
@Composable
internal fun QueuedRow(one: AutoQueued, autos: Autos, book: AutosBook, now: Double, onUrl: (String) -> Unit) {
    val name = plainText(one.name)
    val next = autos.queue.firstOrNull { it.why == one.why && it.rule == one.rule } == one
    PageRow {
        PendingWords(one.title, name, listOf(plainText(one.says), plainText(one.does), name), one.url, onUrl)
        KText(one.whyWord(next, now).replaceFirstChar(Char::uppercase), Kampr.tokens.type.captionSmall, Kampr.tokens.color.text, maxLines = 2)
        if (book.changes) {
            val idle = one.id !in book.working
            Joined {
                QuietAction("Drop", { book.dismiss(one.id) }, enabled = idle, label = "Drop: $name")
                QuietAction("Run now", { book.run(one.id) }, enabled = idle, label = "Run now: $name")
            }
        }
    }
}

@Composable
internal fun WaitingRow(one: AutoWaiting, book: AutosBook, now: Double, onUrl: (String) -> Unit) {
    val name = plainText(one.name)
    PageRow {
        PendingWords(one.title, name, listOf(plainText(one.says), plainText(one.does), name, faceOf(one.at, now)), one.url, onUrl)
        if (book.changes) {
            val idle = one.id !in book.working
            Joined {
                QuietAction("Not now", { book.dismiss(one.id) }, enabled = idle, label = "Not now: $name")
                PrimaryAction("Run", { book.run(one.id) }, style = Kampr.tokens.type.buttonSmall, vertical = 10.dp, enabled = idle, label = "Run: $name")
            }
        }
    }
}

@Composable
internal fun LoggedRow(one: AutoLogged, now: Double, actions: AutosActions) {
    val tokens = Kampr.tokens
    val name = plainText(one.name)
    val title = plainText(one.title)
    val url = one.url?.let(::httpsUrl)
    val go: (() -> Unit)? = when {
        one.pane != null -> ({ actions.onPane(one.pane) })
        url != null -> ({ actions.onUrl(url) })
        else -> null
    }
    val outcome = listOfNotNull(outcomeWord(one.outcome), one.why?.let(::plainText)).filter { it.isNotEmpty() }.joinToString(" · ")
    PageRow(if (go == null) Modifier else Modifier.touchable().action(listOf(name, title, outcome).filter { it.isNotEmpty() }.joinToString(", "), go), gap = 4.dp) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            KText(name, tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f))
            KText(faceOf(one.at, now), tokens.type.captionSmall, tokens.color.mute)
        }
        if (title.isNotEmpty()) KText(title, tokens.type.caption, tokens.color.dim, maxLines = 2)
        KText(outcome, tokens.type.captionSmall, if (one.outcome == "failed") tokens.color.blocked else tokens.color.mute, maxLines = 3)
    }
}

@Composable
internal fun Words(title: String, detail: String, lines: Int = 2) {
    val tokens = Kampr.tokens
    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
        KText(title, tokens.type.bodyStrong, tokens.color.text, maxLines = 2)
        KText(detail, tokens.type.captionSmall, tokens.color.dim, maxLines = lines)
    }
}

internal fun faceOf(seconds: Long, now: Double): String {
    val at = seconds * 1000.0
    return dayFace(at, now, localOffsetMillis(at))
}
