package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ago
import dev.kampr.shared.model.homeRelative
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.displayArgv
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.ResumeRecord

private fun programOf(record: ResumeRecord): String = record.argv.firstOrNull()?.substringAfterLast('/')?.ifEmpty { null } ?: "command"

private fun nameOf(record: ResumeRecord): String = record.label?.takeIf { record.shell } ?: programOf(record)

private fun beside(record: ResumeRecord): String? = (if (record.shell) record.workspace else record.label)?.takeIf { it != nameOf(record) }

private fun whatOf(record: ResumeRecord, now: Double): String = if (record.shell) listOfNotNull("shell", record.ended?.let { ago(it, now) }).joinToString(", ") else displayArgv(record.argv)

private fun whereOf(record: ResumeRecord): String? = record.cwd?.let(::homeRelative)

private fun resumeSpoken(record: ResumeRecord, now: Double): String = listOfNotNull(
    nameOf(record),
    whereOf(record)?.let { "in $it" },
    if (record.shell) whatOf(record, now) else "runs ${whatOf(record, now)}",
    if (record.shell) record.workspace?.let { "in workspace $it" } else record.label?.let { "was $it" },
).joinToString(", ")

// The tap is the only consent a command gets, so one that its row had to cut is opened by the first
// press and run by the second, whose button is somewhere else. A shell runs nothing of anybody's.
@Composable
fun ResumeRecordRow(node: NodeInfo, record: ResumeRecord, ctx: HerdRowsCtx, open: Boolean, onRead: () -> Unit) {
    val tokens = Kampr.tokens
    val manage = LocalManage.current
    val name = nameOf(record)
    val now = ctx.now()
    val line = listOfNotNull(whatOf(record, now), whereOf(record)).joinToString(" · ")
    var room by remember { mutableIntStateOf(0) }
    // A UI face draws `--` as one dash, which is not what a command would be run with.
    val style = if (record.shell) tokens.type.micro else tokens.type.meta
    val drawn = elidedMiddle(line, style, room)
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.padding(start = 12.dp).heightIn(min = if (ctx.look.rows) LANDSCAPE_TOUCH else ctx.look.control),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                Modifier
                    .weight(1f)
                    .action(resumeSpoken(record, now), onRead, state = if (open) "expanded" else "collapsed")
                    .heightIn(min = if (ctx.look.rows) LANDSCAPE_TOUCH else ctx.look.control)
                    .padding(vertical = 5.dp)
                    .onSizeChanged { room = it.width },
                verticalArrangement = Arrangement.spacedBy(1.dp, Alignment.CenterVertically),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                    KText(name, tokens.type.cardTitleQuiet, tokens.color.text, Modifier.weight(1f, fill = false), overflow = ELIDE_MIDDLE)
                    beside(record)?.let { KText(it, tokens.type.micro, tokens.color.accent, Modifier.weight(1f, fill = false)) }
                }
                if (!open) KText(drawn, style, tokens.color.mute)
            }
            if (!open) {
                ResumeChip(name, ctx.look.control) {
                    if (record.shell || drawn == line) manage.resume(node.id, record) else onRead()
                }
            }
            GlyphAction(KamprIcons.cross, "Dismiss $name", tokens.color.mute, ctx.look.control, chip = 22.dp) {
                manage.dismissResume(node.id, record)
            }
        }
        if (open) ResumeRead(record, now) { manage.resume(node.id, record) }
    }
}

@Composable
private fun ResumeChip(name: String, target: Dp, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    Box(Modifier.height(target).action("Resume $name", onClick, shape).padding(horizontal = 6.dp), contentAlignment = Alignment.Center) {
        Box(Modifier.background(tokens.color.accent, shape).padding(horizontal = 9.dp, vertical = 4.dp)) {
            DisableSelection { KText("Resume", tokens.type.badge, tokens.color.onAccent) }
        }
    }
}

@Composable
private fun ResumeRead(record: ResumeRecord, now: Double, onResume: () -> Unit) {
    val tokens = Kampr.tokens
    Column(
        Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 10.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        KText(whatOf(record, now), tokens.type.meta, tokens.color.text, maxLines = Int.MAX_VALUE)
        record.cwd?.let { KText("in ${homeRelative(it)}", tokens.type.meta, tokens.color.mute, maxLines = Int.MAX_VALUE) }
        if (record.shell) record.workspace?.let { KText("workspace $it", tokens.type.meta, tokens.color.mute, maxLines = 2) }
        PrimaryAction(
            if (record.shell) "Resume" else "Run it",
            onResume,
            Modifier.padding(top = 5.dp).fillMaxWidth(),
            tokens.type.buttonSmall,
            8.dp,
            label = "${if (record.shell) "Resume" else "Run"} ${nameOf(record)} as shown",
        )
    }
}
