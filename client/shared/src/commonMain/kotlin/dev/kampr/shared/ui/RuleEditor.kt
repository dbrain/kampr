package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AutoNames
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.model.RuleDraft
import dev.kampr.shared.model.summary
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.Autos
import dev.kampr.shared.wire.NodeInfo

class RuleEditorActions(
    val onDraft: (RuleDraft) -> Unit,
    val onPane: (String) -> Unit,
    // Leaves the editor, whether or not anything was kept.
    val onDone: () -> Unit,
)

@Composable
fun RuleEditor(book: AutosBook, draft: RuleDraft, nodes: List<NodeInfo>, names: AutoNames, now: Double, actions: RuleEditorActions, picker: PickPane, modifier: Modifier = Modifier) {
    val autos = book.autos
    fun change(next: RuleDraft) {
        book.forgetTry()
        actions.onDraft(next)
    }
    Page(if (draft.was.id == null) "New automation" else "Edit automation", actions.onDone, modifier) {
        AutoNews(book, actions.onPane)
        if (autos == null) {
            PageNote("Asking for the automations…")
            return@Page
        }
        if (draft.builtin) {
            PageRow { Words(plainText(draft.name), draft.rule(autos).summary(autos, names), lines = 6) }
            PageNote("This one is built in. You can narrow it here or switch it off in the list, but not delete it.")
            RuleTests(draft, autos, ::change)
        } else {
            PageRow { KField(draft.suggestedName(autos), draft.name, style = Kampr.tokens.type.body, label = "Name") { change(draft.copy(name = it)) } }
            RuleTriggers(draft, autos, ::change)
            RuleTests(draft, autos, ::change)
            RuleActs(draft, autos, nodes, names, picker, ::change)
            RuleStart(draft, ::change)
            RuleLasts(draft, now, ::change)
        }
        RuleMost(draft, ::change)
        TryIt(book, draft, autos, now)
        val missing = draft.missing()
        missing?.let { PageNote(it) }
        SheetActions(
            "Save",
            { book.save(draft.rule(autos), actions.onDone) },
            onCancel = actions.onDone,
            enabled = missing == null && AutoOp.SET !in book.working,
            confirmLabel = "Save this automation",
        )
        val id = draft.was.id
        if (id != null && !draft.builtin) Delete(draft, id, book, actions.onDone)
    }
}

@Composable
private fun TryIt(book: AutosBook, draft: RuleDraft, autos: Autos, now: Double) {
    val tokens = Kampr.tokens
    PageSection("Try it")
    PageRow {
        Quiet("Shows what this would have done lately. Nothing is started.")
        QuietAction("Try it", { book.tryOut(draft.rule(autos)) }, enabled = draft.on.isNotEmpty(), label = "Show what this would have done lately")
        val tried = book.tried ?: return@PageRow
        val would = tried.would
        when {
            tried.failed != null -> KText("Not tried · ${tried.failed}", tokens.type.caption, tokens.color.blocked, maxLines = 4)
            would == null -> Quiet("Asking…")
            would.isEmpty() -> KText("Nothing lately would have started it.", tokens.type.caption, tokens.color.dim, maxLines = 2)
            else -> for (one in would) Words(plainText(one.title), listOf(plainText(one.does), faceOf(one.at, now)).filter { it.isNotEmpty() }.joinToString(" · "), lines = 4)
        }
    }
}

@Composable
private fun Delete(draft: RuleDraft, id: String, book: AutosBook, onDone: () -> Unit) {
    var sure by rememberSaveable { mutableStateOf(false) }
    PageRow {
        if (!sure) {
            QuietAction("Delete…", { sure = true }, label = "Delete this automation")
            return@PageRow
        }
        Column(Modifier.announce("Delete ${plainText(draft.was.name)}? Confirm or cancel.", urgent = true), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            KText("Delete ${plainText(draft.was.name)}?", Kampr.tokens.type.bodyStrong, Kampr.tokens.color.text, maxLines = 2)
            Row {
                Joined {
                    QuietAction("Cancel", { sure = false }, label = "Keep it")
                    PrimaryAction("Delete", { book.drop(id, onDone) }, style = Kampr.tokens.type.buttonSmall, vertical = 10.dp, enabled = id !in book.working, danger = true)
                }
            }
        }
    }
}
