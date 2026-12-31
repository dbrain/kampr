package dev.kampr.conversation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.DiffCounts
import dev.kampr.conversation.diff.diffCounts
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Icon
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.wire.Block

// What a call did, in the reader's words, for the tools every harness has some spelling of. A name
// nobody here knows is said as the harness says it: a guess would be worse than the word.
enum class ToolKind(val verb: String?, val icon: Icon) {
    Read("Read", ConversationIcons.file),
    Edit("Edited", ConversationIcons.pencil),
    Write("Wrote", ConversationIcons.pencil),
    Shell("Ran", KamprIcons.shell),
    Search("Searched", KamprIcons.search),
    Web("Looked up", KamprIcons.globe),
    EnterPlan("Started planning", ConversationIcons.plan),
    PresentPlan("Presented a plan", ConversationIcons.plan),
    Other(null, KamprIcons.tool),
}

fun toolKind(name: String): ToolKind = when (name.lowercase().replace("_", "").replace("-", "")) {
    "read", "readfile", "notebookread", "view", "viewimage" -> ToolKind.Read
    "edit", "multiedit", "editfile", "applypatch", "notebookedit", "strreplace" -> ToolKind.Edit
    "write", "writefile", "createfile" -> ToolKind.Write
    "bash", "shell", "exec", "execcommand", "runcommand", "terminal" -> ToolKind.Shell
    "grep", "glob", "search", "ls", "listdir", "find" -> ToolKind.Search
    "webfetch", "websearch", "fetch" -> ToolKind.Web
    "enterplanmode" -> ToolKind.EnterPlan
    "exitplanmode" -> ToolKind.PresentPlan
    else -> ToolKind.Other
}

fun toolVerb(tool: Block.Tool): String = toolKind(tool.name).verb?.takeIf { tool.state == "done" } ?: tool.name

fun diffTally(detail: List<Block>): DiffCounts? {
    val counts = detail.filterIsInstance<Block.Diff>().map { it.cut.counts() ?: diffCounts(it.text) }
    if (counts.isEmpty()) return null
    return DiffCounts(counts.sumOf { it.added }, counts.sumOf { it.removed })
}

@Composable
fun ToolGlyph(icon: Icon, tone: Color) {
    Box(Modifier.size(16.dp), contentAlignment = Alignment.Center) { IconGlyph(icon, 14.dp, tone) }
}

@Composable
fun ToolLine(modifier: Modifier = Modifier, content: @Composable RowScope.() -> Unit) {
    Row(
        modifier.padding(vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        content = content,
    )
}

fun foldIcon(open: Boolean): Icon = if (open) ConversationIcons.chevronUp else ConversationIcons.chevronDown

@Composable
fun FoldGlyph(open: Boolean) {
    IconGlyph(foldIcon(open), 11.dp, Kampr.tokens.color.mute)
}
