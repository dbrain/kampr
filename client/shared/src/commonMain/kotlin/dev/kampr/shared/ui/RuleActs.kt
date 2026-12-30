package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AutoNames
import dev.kampr.shared.model.DraftAct
import dev.kampr.shared.model.NO_MACHINE
import dev.kampr.shared.model.NO_SESSION
import dev.kampr.shared.model.RuleDraft
import dev.kampr.shared.model.actWord
import dev.kampr.shared.model.fills
import dev.kampr.shared.model.unfilled
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.ACT_NOTIFY
import dev.kampr.shared.wire.ACT_PROMPT
import dev.kampr.shared.wire.ACT_RUN
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.Autos
import dev.kampr.shared.wire.NodeInfo

private val DRAWN = setOf(ACT_NOTIFY, ACT_RUN, ACT_PROMPT)
private val SHELL = setOf("|", "||", "&", "&&", ">", ">>", "<", ";")
private const val PROMPT_LINES = 6

@Immutable
internal class Fills(private val autos: Autos, private val on: List<String>) {
    val names: List<String> = autos.fills(on)
    fun missing(text: String): List<String> = autos.unfilled(text, on)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RuleActs(draft: RuleDraft, autos: Autos, nodes: List<NodeInfo>, names: AutoNames, picker: PickPane, onDraft: (RuleDraft) -> Unit) {
    val fills = Fills(autos, draft.on)
    PageSection("Do")
    for (row in draft.acts) {
        key(row.row) {
            val word = autos.actWord(row.act.act)
            PageRow {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    KText(word, Kampr.tokens.type.bodyStrong, Kampr.tokens.color.text, Modifier.weight(1f))
                    GlyphTarget(KamprIcons.cross, "Remove: $word", Kampr.tokens.color.mute, { onDraft(draft.dropAct(row.row)) }, target = LANDSCAPE_TOUCH, glyph = 13.dp)
                }
                when (row.act.act) {
                    ACT_NOTIFY -> Unit
                    ACT_RUN -> RunAct(row, nodes, fills, { onDraft(draft.act(row.row, it)) }) { onDraft(draft.type(row.row, it)) }
                    ACT_PROMPT -> PromptAct(row, names, fills, picker) { onDraft(draft.act(row.row, it)) }
                    else -> Quiet("This app is too old to change this one. It is kept as it is.")
                }
            }
        }
    }
    PageRow(gap = 8.dp) {
        if (draft.acts.isNotEmpty()) Quiet("Then")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (action in autos.actions.filter { it.name in DRAWN }) {
                val word = autos.actWord(action.name)
                Chip(word, false, { onDraft(draft.addAct(AutoAct(action.name))) }, label = "Add: $word")
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RunAct(row: DraftAct, nodes: List<NodeInfo>, fills: Fills, onAct: (AutoAct) -> Unit, onType: (String) -> Unit) {
    val act = row.act
    val listed = nodes.map { it.id to it.name } + listOfNotNull(act.node?.takeIf { id -> id.isNotEmpty() && nodes.none { it.id == id } }?.let { it to it })
    if (act.node.isNullOrEmpty()) Needed(NO_MACHINE)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for ((id, name) in listed) Chip(plainText(name), id == act.node, { onAct(act.copy(node = id)) }, label = "Run on ${plainText(name)}")
    }
    KField("command and its words", row.typed, label = "Command to run", onText = onType)
    if (act.args.any { it in SHELL }) Quiet("No shell reads this, so | and && are only words to the command.")
    KField("folder, if it matters", act.cwd.orEmpty(), label = "Folder to run it in") { onAct(act.copy(cwd = it.ifEmpty { null })) }
    FillsRow(row.typed, fills, onType)
}

@Composable
private fun PromptAct(row: DraftAct, names: AutoNames, fills: Fills, picker: PickPane, onAct: (AutoAct) -> Unit) {
    var picking by rememberSaveable { mutableStateOf(false) }
    val act = row.act
    val pane = act.pane?.ifEmpty { null }
    if (pane == null) Needed(NO_SESSION)
    ChosenPane(pane?.let(names.pane)) { picking = true }
    PromptField(act.text.orEmpty(), fills) { onAct(act.copy(text = it)) }
    if (picking) {
        picker({
            onAct(act.copy(pane = it))
            picking = false
        }) { picking = false }
    }
}

@Composable
internal fun ChosenPane(name: String?, onChoose: () -> Unit) {
    val tokens = Kampr.tokens
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        KText(name?.let(::plainText) ?: "No session chosen", tokens.type.body, if (name == null) tokens.color.mute else tokens.color.text, Modifier.weight(1f), maxLines = 2)
        QuietAction(if (name == null) "Choose…" else "Change…", onChoose, label = "Choose the session to prompt")
    }
}

@Composable
internal fun PromptField(text: String, fills: Fills, onText: (String) -> Unit) {
    KField("what to say to it", text, style = Kampr.tokens.type.body, label = "What to say", lines = TextFieldLineLimits.MultiLine(maxHeightInLines = PROMPT_LINES), onText = onText)
    FillsRow(text, fills, onText)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FillsRow(text: String, fills: Fills, onText: (String) -> Unit) {
    val holes = fills.missing(text)
    if (holes.isNotEmpty()) KText("${holes.joinToString(" and ")} can't be filled in here.", Kampr.tokens.type.captionSmall, Kampr.tokens.color.blocked, maxLines = 2)
    if (fills.names.isEmpty()) return
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Quiet("Filled in from what happened")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (name in fills.names) Chip("{$name}", false, { onText(if (text.isEmpty() || text.last().isWhitespace()) "$text{$name}" else "$text {$name}") }, quiet = true, label = "Put in {$name}")
        }
    }
}

// Something a rule cannot be kept without.
@Composable
internal fun Needed(text: String) = KText(text, Kampr.tokens.type.captionSmall, Kampr.tokens.color.working, maxLines = 2)

@Composable
internal fun Quiet(text: String) = KText(text, Kampr.tokens.type.captionSmall, Kampr.tokens.color.mute, maxLines = 3)
