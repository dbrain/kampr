package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.FilesIcons
import dev.kampr.shared.review.PullThing
import dev.kampr.shared.review.verdict
import dev.kampr.shared.review.where
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.DiffSpot
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.util.plainLines
import dev.kampr.shared.util.plainText
import dev.kampr.shared.util.relativeSeconds
import dev.kampr.shared.wire.PullCheck
import dev.kampr.shared.wire.PullSaid

private const val LINES_SHOWN = 8
private const val CHARS_SHOWN = 600

private val PullThing.title: String get() = when (this) {
    is PullThing.Thread -> thread.where
    is PullThing.Said -> said.verdict
    is PullThing.Check -> plainText(check.name)
}

private val PullThing.page: String? get() = when (this) {
    is PullThing.Thread -> thread.url
    is PullThing.Said -> said.url
    is PullThing.Check -> check.url
}?.let(::httpsUrl)

// `picked` is null on a device that may not send, and `spot` where its lines are not in the diff.
@Composable
internal fun ThingRow(thing: PullThing, picked: Boolean?, spot: DiffSpot?, now: Double, onPick: (Boolean) -> Unit, onSpot: (DiffSpot) -> Unit) {
    val tokens = Kampr.tokens
    val browser = LocalUriHandler.current
    val title = thing.title
    Row(Modifier.widthIn(max = 760.dp).fillMaxWidth().padding(bottom = 6.dp)) {
        if (picked != null) {
            val label = if (picked) "Leave out $title" else "Pick $title"
            GlyphTarget(if (picked) FilesIcons.read else FilesIcons.unread, label, if (picked) tokens.color.accent else tokens.color.mute, { onPick(!picked) }, target = LANDSCAPE_TOUCH, glyph = 16.dp)
        }
        Column(Modifier.weight(1f).padding(start = if (picked == null) 0.dp else 4.dp)) {
            val goes = if (spot == null) Modifier else Modifier.action("Go to $title in the changes", { onSpot(spot) })
            Row(Modifier.fillMaxWidth().then(goes).touchable(LANDSCAPE_TOUCH), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                KText(title, tokens.type.caption, if (spot == null) tokens.color.text else tokens.color.accent, Modifier.weight(1f, fill = false), maxLines = 2)
                if (thing is PullThing.Thread && thing.thread.outdated) KText("outdated", tokens.type.micro, tokens.color.mute)
            }
            SelectionContainer {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    when (thing) {
                        is PullThing.Thread -> for (one in thing.thread.said) Speech(one, now, named = true)
                        is PullThing.Said -> Speech(thing.said, now, named = false)
                        is PullThing.Check -> CheckSays(thing.check)
                    }
                }
            }
        }
        thing.page?.let { url -> GlyphTarget(KamprIcons.open, "Open $title on GitHub", tokens.color.mute, { browser.openUri(url) }, target = LANDSCAPE_TOUCH, glyph = 14.dp) }
    }
}

@Composable
private fun Speech(said: PullSaid, now: Double, named: Boolean) {
    val tokens = Kampr.tokens
    val age = said.`when`.takeIf { it > 0 }?.let { relativeSeconds(it, now) }?.let { if (it == "now") "just now" else "$it ago" }
    val by = listOfNotNull(plainText(said.who).takeIf { named }, "bot".takeIf { said.bot }, age).joinToString(" · ")
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        if (by.isNotEmpty()) KText(by, tokens.type.micro, tokens.color.mute)
        Long(plainLines(said.text))
    }
}

@Composable
private fun CheckSays(check: PullCheck) {
    val tokens = Kampr.tokens
    check.summary?.let { Long(plainLines(it)) }
    for (note in check.notes) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (note.where.isNotEmpty()) KText(note.where, tokens.type.micro, tokens.color.mute, maxLines = 2)
            Long(plainLines(note.text))
        }
    }
}

@Composable
private fun Long(lines: List<String>) {
    val tokens = Kampr.tokens
    val text = lines.joinToString("\n")
    if (text.isEmpty()) return
    var whole by rememberSaveable { mutableStateOf(false) }
    val long = lines.size > LINES_SHOWN || text.length > CHARS_SHOWN
    KText(text, tokens.type.caption, tokens.color.text, maxLines = if (whole || !long) Int.MAX_VALUE else LINES_SHOWN)
    if (long) HunkVerb(if (whole) "Show less" else "Show all of it", if (whole) "Show less" else "Show all of it", tokens.color.accent) { whole = !whole }
}
