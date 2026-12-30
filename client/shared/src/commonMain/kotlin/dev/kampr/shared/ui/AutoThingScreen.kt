package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.AutoNames
import dev.kampr.shared.model.AutosBook
import dev.kampr.shared.model.acts
import dev.kampr.shared.model.aloneRule
import dev.kampr.shared.model.promptNow
import dev.kampr.shared.model.starters
import dev.kampr.shared.model.summary
import dev.kampr.shared.model.thingWord
import dev.kampr.shared.model.value
import dev.kampr.shared.model.whenPushed
import dev.kampr.shared.model.widerRule
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.ACT_PROMPT
import dev.kampr.shared.wire.AutoAbout
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.Autos

// Draws a picker over the page and says what was picked.
typealias PickPane = @Composable (onPick: (String) -> Unit, onDismiss: () -> Unit) -> Unit

class AutoThingActions(
    val onBack: () -> Unit,
    val onEdit: (AutoRule) -> Unit,
    val onPane: (String) -> Unit,
)

// One pull request, session, machine or container, and what this herd does about it.
@Composable
fun AutoThingScreen(key: String, book: AutosBook, names: AutoNames, now: Double, actions: AutoThingActions, picker: PickPane, modifier: Modifier = Modifier) {
    val autos = book.autos
    // Until this one is asked about, the book still holds the last.
    val thing = book.thing?.takeIf { it.key == key }
    val about = thing?.about
    Page("Automate", actions.onBack, modifier) {
        AutoNews(book, actions.onPane)
        thing?.failed?.let { PageNote("Nothing known about this · $it") }
        if (autos == null || about == null) {
            if (thing?.failed == null && book.failed == null) PageNote("Asking what is known about this…")
            return@Page
        }
        PageRow { Words(plainText(about.title), "This ${thingWord(about.source)}") }
        if (autos.actions.any { it.name == ACT_PROMPT } && about.value("url") != null) PromptNow(about, autos, thing.key, names, book, picker)
        about.whenPushed(autos, thing.key)?.let {
            NavRow(KamprIcons.branch, "When it has new commits, prompt…", "Once, and only for this ${thingWord(about.source)}", "When it has new commits, prompt an agent") { actions.onEdit(it) }
        }
        for (starter in about.starters(autos)) StarterRow(starter, starter.rule.summary(autos, names)) { actions.onEdit(starter.rule) }
        NewRules(about, autos, thing.key, actions.onEdit)
        PageSection("Automations that fit")
        val fitting = autos.rules.filter { it.id in about.rules }
        if (fitting.isEmpty()) PageNote("None of them are about this.")
        for (rule in fitting) {
            val runs = { book.now(rule, key) }.takeIf { rule.acts }
            key(rule.id) { RuleRow(rule, autos, names, now, book, { actions.onEdit(rule) }, runs) }
        }
    }
}

@Composable
private fun NewRules(about: AutoAbout, autos: Autos, key: String, onEdit: (AutoRule) -> Unit) {
    val wider = about.widerRule(autos)
    val alone = about.aloneRule(autos, key)
    val scope = wider.`when`.lastOrNull()?.value?.let(::plainText)
    NavRow(KamprIcons.plus, "New rule about this", scope?.let { "Every time, for $it" } ?: "Every time", "New rule about this") { onEdit(wider) }
    if (alone != null) {
        val just = "New rule for just this ${thingWord(about.source)}"
        NavRow(KamprIcons.plus, just, "Once, then it is taken away", just) { onEdit(alone) }
    }
}

@Composable
private fun PromptNow(about: AutoAbout, autos: Autos, key: String, names: AutoNames, book: AutosBook, picker: PickPane) {
    var picking by rememberSaveable { mutableStateOf(false) }
    var pane by rememberSaveable { mutableStateOf<String?>(null) }
    var text by rememberSaveable { mutableStateOf("Look at {url}") }
    val chosen = pane
    if (chosen == null) {
        NavRow(KamprIcons.chat, "Prompt an open agent about this now", "Choose the session, then what to say", "Prompt an open agent about this now") { picking = true }
    } else {
        PageRow {
            Quiet("Prompt now")
            ChosenPane(names.pane(chosen)) { picking = true }
            PromptField(text, Fills(autos, about.promptNow(autos, key, chosen, text).on)) { text = it }
            val idle = AutoOp.NOW !in book.working && text.isNotBlank()
            PrimaryAction("Send", { book.now(about.promptNow(autos, key, chosen, text), key) }, vertical = 12.dp, enabled = idle, label = "Send this prompt now")
        }
    }
    if (picking) {
        picker({
            pane = it
            picking = false
        }) { picking = false }
    }
}
