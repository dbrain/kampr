package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import dev.kampr.shared.util.parseArgs
import dev.kampr.shared.util.typedArgs
import dev.kampr.shared.wire.ACT_PROMPT
import dev.kampr.shared.wire.ACT_RUN
import dev.kampr.shared.wire.AUTO_START
import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.Autos

@Immutable
data class DraftTest(val row: Int, val test: AutoTest)

// `typed` is the command as somebody is typing it, which half way through is not yet its words.
@Immutable
data class DraftAct(val row: Int, val act: AutoAct, val typed: String)

// A rule on its way through the editor. `was` is what it was opened on, and what the editor does
// not show of it goes back as it came.
@Immutable
data class RuleDraft(
    val was: AutoRule,
    val name: String,
    val on: List<String>,
    val tests: List<DraftTest>,
    val acts: List<DraftAct>,
    val start: String,
    val once: Boolean,
    val until: Long?,
    val most: String,
    private val rows: Int,
) {
    val builtin: Boolean get() = was.builtin

    fun pick(trigger: String): RuleDraft = copy(on = if (trigger in on) on - trigger else on + trigger)

    fun addTest(test: AutoTest): RuleDraft = copy(tests = tests + DraftTest(rows, test), rows = rows + 1)

    fun test(row: Int, test: AutoTest): RuleDraft = copy(tests = tests.map { if (it.row == row) it.copy(test = test) else it })

    fun dropTest(row: Int): RuleDraft = copy(tests = tests.filterNot { it.row == row })

    fun addAct(act: AutoAct): RuleDraft = copy(acts = acts + DraftAct(rows, act, typedArgs(act.args)), rows = rows + 1)

    fun act(row: Int, act: AutoAct): RuleDraft = copy(acts = acts.map { if (it.row == row) it.copy(act = act) else it })

    fun type(row: Int, typed: String): RuleDraft = copy(acts = acts.map { if (it.row == row) it.copy(act = it.act.copy(args = parseArgs(typed)), typed = typed) else it })

    fun dropAct(row: Int): RuleDraft = copy(acts = acts.filterNot { it.row == row })

    fun suggestedName(autos: Autos): String = on.firstOrNull()?.let(autos::triggerWord) ?: "New automation"

    fun rule(autos: Autos): AutoRule = was.copy(
        name = name.trim().ifEmpty { suggestedName(autos) },
        on = on,
        `when` = tests.map { it.test.copy(value = it.test.value.trim()) },
        `do` = acts.map { it.act.trimmed() },
        start = start,
        once = once,
        until = until,
        most = most.trim().toIntOrNull(),
    )

    // Why it cannot be kept yet, or null once it can.
    fun missing(): String? = when {
        on.isEmpty() -> "Choose when it starts."
        tests.any { it.test.value.isBlank() } -> "A condition has nothing to compare with."
        acts.isEmpty() -> "Choose what it does."
        else -> acts.firstNotNullOfOrNull { it.act.missing() } ?: "The daily limit is a number, 1 or more.".takeIf { most.isNotBlank() && (most.trim().toIntOrNull() ?: 0) < 1 }
    }
}

fun draftOf(rule: AutoRule): RuleDraft {
    val bare = RuleDraft(rule, rule.name, rule.on, emptyList(), emptyList(), rule.start, rule.once, rule.until, rule.most?.toString().orEmpty(), rows = 0)
    val tested = rule.`when`.fold(bare, RuleDraft::addTest)
    return rule.`do`.fold(tested, RuleDraft::addAct)
}

fun newDraft(): RuleDraft = draftOf(AutoRule(start = AUTO_START))

private fun AutoAct.trimmed(): AutoAct = copy(cwd = cwd?.trim()?.ifEmpty { null })

private fun AutoAct.missing(): String? = when (act) {
    ACT_RUN -> when {
        node.isNullOrEmpty() -> "Choose the machine to run on."
        args.isEmpty() -> "Type the command to run."
        else -> null
    }

    ACT_PROMPT -> when {
        pane.isNullOrEmpty() -> "Choose the session to prompt."
        text.isNullOrBlank() -> "Type what to say to it."
        else -> null
    }

    else -> null
}
