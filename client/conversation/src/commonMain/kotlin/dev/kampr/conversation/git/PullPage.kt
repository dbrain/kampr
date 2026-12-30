package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.SectionLabel
import dev.kampr.conversation.foldIcon
import dev.kampr.shared.model.name
import dev.kampr.shared.model.standing
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.review.PullPicks
import dev.kampr.shared.review.PullThing
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.DiffSpot
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.asHeading
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.BranchPull

private val WIDE = 760.dp

// `picks` is null on a device that may not send.
@Composable
internal fun PullPage(pull: BranchPull, picks: PullPicks?, spots: Map<String, DiffSpot>, onPick: (PullThing, Boolean) -> Unit, onSpot: (DiffSpot) -> Unit, modifier: Modifier = Modifier) {
    val safe = LocalSafeArea.current
    val now = remember(pull) { wallClockMillis() }
    var settled by rememberSaveable { mutableStateOf(false) }
    val (resolved, unresolved) = pull.threads.partition { it.resolved }
    LazyColumn(
        modifier.fillMaxWidth(),
        contentPadding = PaddingValues(start = 12.dp + safe.left, end = 8.dp + safe.right, bottom = 16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        fun section(title: String, things: List<PullThing>) {
            if (things.isEmpty()) return
            item(key = title) { SectionLabel("$title · ${things.size}", Modifier.widthIn(max = WIDE).fillMaxWidth()) }
            things(things) { thing -> ThingRow(thing, picks?.has(thing), (thing as? PullThing.Thread)?.let { spots[it.thread.id] }, now, { onPick(thing, it) }, onSpot) }
        }
        item(key = "head") { Head(pull) }
        section("Failing checks", pull.failing.map(PullThing::Check))
        section("Unresolved", unresolved.map(PullThing::Thread))
        section("Reviews", pull.said.map(PullThing::Said))
        if (resolved.isNotEmpty()) {
            item(key = "resolved") { Settled(resolved.size, settled) { settled = !settled } }
            if (settled) things(resolved.map(PullThing::Thread)) { thing -> ThingRow(thing, picks?.has(thing), spots[(thing as PullThing.Thread).thread.id], now, { onPick(thing, it) }, onSpot) }
        }
        item(key = "rest") { Rest(pull) }
    }
}

private fun LazyListScope.things(things: List<PullThing>, row: @Composable (PullThing) -> Unit) = itemsIndexed(things, key = { at, thing -> "$at ${thing.id}" }) { _, thing -> row(thing) }

@Composable
private fun Head(pull: BranchPull) {
    val tokens = Kampr.tokens
    Column(Modifier.widthIn(max = WIDE).fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        KText(plainText(pull.title), tokens.type.cardTitle, tokens.color.text, Modifier.asHeading(), maxLines = 4)
        KText(listOf(pull.name, if (pull.state == "open") "open" else "", plainText(pull.author)).filter { it.isNotEmpty() }.joinToString(" · "), tokens.type.captionSmall, tokens.color.mute)
        Facts(pull.standing())
        if (pull.passed > 0 && pull.checks != "pass") KText("${counted(pull.passed, "check")} passed", tokens.type.captionSmall, tokens.color.mute)
    }
}

@Composable
private fun Settled(count: Int, open: Boolean, onToggle: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier.widthIn(max = WIDE).fillMaxWidth().padding(top = 8.dp).touchable().asHeading()
            .action("Resolved, $count", onToggle, state = if (open) "expanded" else "collapsed"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        IconGlyph(foldIcon(open), 11.dp, tokens.color.mute)
        KText("Resolved · $count", tokens.type.caption, tokens.color.dim)
    }
}

@Composable
private fun Rest(pull: BranchPull) {
    val tokens = Kampr.tokens
    val left = listOf("failing" to "failing check", "threads" to "thread", "said" to "review")
        .mapNotNull { (list, word) -> pull.more[list]?.takeIf { it > 0 }?.let { counted(it, word) } }
    val said = when {
        left.isNotEmpty() -> "${left.joinToString(", ")} more on GitHub"
        pull.failing.isEmpty() && pull.threads.isEmpty() && pull.said.isEmpty() -> "Nobody has said anything, and no check has failed."
        else -> return
    }
    KText(said, tokens.type.captionSmall, tokens.color.mute, Modifier.widthIn(max = WIDE).fillMaxWidth().padding(vertical = 14.dp), maxLines = 3)
}
