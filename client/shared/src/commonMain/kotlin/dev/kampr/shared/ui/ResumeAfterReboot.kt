package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Fold
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ResumeRecord
import kotlinx.coroutines.delay

private const val SHOWN = 3
private const val SURE_FOR = 4_000L

// docs/25, under `[native] resume = "ask"`: what a boot left on this machine. Nothing at all where
// the machine has none, keeps no sessions, or predates the op.
@Composable
fun ResumeAfterReboot(node: NodeInfo, ctx: HerdRowsCtx, machine: String? = null) {
    val manage = LocalManage.current
    if (!manage.enabled) return
    val records = manage.resumable(node.id)
    if (records.isEmpty()) return
    val open = ctx.folds.open(node.id, Fold.Resume)
    Column(Modifier.fillMaxWidth().padding(bottom = if (open) 4.dp else 0.dp)) {
        ResumeHeading(node, records, open, ctx, machine)
        if (open) ResumeRows(node, records, ctx)
    }
}

@Composable
private fun ResumeHeading(node: NodeInfo, records: List<ResumeRecord>, open: Boolean, ctx: HerdRowsCtx, machine: String?) {
    val tokens = Kampr.tokens
    Row(verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier
                .weight(1f)
                .heightIn(min = ctx.look.control)
                .asHeading()
                .action(
                    "Resume after reboot on ${node.name}, ${records.size}",
                    { ctx.onFold(node.id, Fold.Resume, !open) },
                    state = if (open) "expanded" else "collapsed",
                )
                .padding(start = ctx.look.inset),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            IconGlyph(if (open) KamprIcons.chevronDown else KamprIcons.chevronRight, 10.dp, tokens.color.mute)
            LabelText(listOfNotNull("After reboot", machine).joinToString(" · "), tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f, fill = false))
            KText("${records.size}", tokens.type.captionSmall, tokens.color.dim)
        }
        if (records.size > 1) {
            ResumeAll(node, records, ctx)
            DismissAll(node, records, ctx)
        }
    }
}

@Composable
private fun ResumeAll(node: NodeInfo, records: List<ResumeRecord>, ctx: HerdRowsCtx) {
    val tokens = Kampr.tokens
    val manage = LocalManage.current
    Box(
        Modifier
            .heightIn(min = ctx.look.control)
            .action("Resume all ${records.size} on ${node.name}", { manage.resumeAll(node.id) })
            .padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        DisableSelection { KText("Resume all", tokens.type.captionSmall, tokens.color.accent) }
    }
}

// Asked twice: it is beside the fold, and what it deletes does not come back.
@Composable
private fun DismissAll(node: NodeInfo, records: List<ResumeRecord>, ctx: HerdRowsCtx) {
    val tokens = Kampr.tokens
    val manage = LocalManage.current
    var sure by remember(records) { mutableStateOf(false) }
    if (sure) {
        LaunchedEffect(Unit) {
            delay(SURE_FOR)
            sure = false
        }
    }
    val said = if (sure) "Dismiss ${records.size}?" else "Dismiss all"
    Box(
        Modifier
            .heightIn(min = ctx.look.control)
            .action(
                if (sure) "Yes, dismiss all ${records.size} on ${node.name}" else "Dismiss all on ${node.name}",
                { if (sure) records.forEach { manage.dismissResume(node.id, it) } else sure = true },
            )
            .padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        DisableSelection { KText(said, tokens.type.captionSmall, if (sure) tokens.color.blocked else tokens.color.dim) }
    }
}

@Composable
private fun ResumeRows(node: NodeInfo, records: List<ResumeRecord>, ctx: HerdRowsCtx) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.md)
    var all by remember(node.id) { mutableStateOf(false) }
    var read by remember(node.id) { mutableStateOf<String?>(null) }
    val more = records.size - SHOWN
    Column(Modifier.fillMaxWidth().background(tokens.color.raise, shape).edge(tokens.card, shape)) {
        for (record in if (all) records else records.take(SHOWN)) {
            key(record.id) {
                ResumeRecordRow(node, record, ctx, read == record.id) { read = record.id.takeIf { it != read } }
            }
        }
        if (more > 0) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = ctx.look.control)
                    .action(
                        if (all) "Show fewer to resume on ${node.name}" else "Show $more more to resume on ${node.name}",
                        { all = !all },
                    )
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                DisableSelection { KText(if (all) "Show fewer" else "$more more", tokens.type.captionSmall, tokens.color.dim) }
            }
        }
    }
}
