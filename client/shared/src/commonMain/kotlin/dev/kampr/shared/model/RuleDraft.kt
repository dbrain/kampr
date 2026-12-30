package dev.kampr.shared.model

import androidx.compose.runtime.Immutable
import dev.kampr.shared.util.parseArgs
import dev.kampr.shared.util.typedArgs
import dev.kampr.shared.wire.ACT_NOTIFY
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

enum class Together { One, Several, All }

private const val MOST_TOGETHER = 50

// What these say is what is so right now, so a notification of one has nothing to wait for.
private val STANDING = setOf("agent.asks", "agent.blocked", "agent.done", "container.adoption")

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
    val wait: Int,
    val together: Together,
    val several: String,
    private val rows: Int,
) {
    val builtin: Boolean get() = was.builtin

    // Whether it runs or prompts, rather than only tells somebody.
    val does: Boolean get() = acts.any { it.act.act != ACT_NOTIFY }

    val waits: Boolean get() = does || once || start != AUTO_START || on.isEmpty() || !STANDING.containsAll(on)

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
        wait = wait.takeIf { it > 0 && waits },
        atOnce = when (together) {
            Together.One -> null
            Together.Several -> several.trim().toIntOrNull()
            Together.All -> 0
        },
    )

    // What is still to be filled in before it can be kept.
    fun missing(): List<String> = listOfNotNull(
        "Choose when it starts.".takeIf { on.isEmpty() },
        "A condition has nothing to compare with.".takeIf { tests.any { it.test.value.isBlank() } },
        "Choose what it does.".takeIf { acts.isEmpty() },
    ) + acts.flatMap { it.act.missing() } + listOfNotNull(
        "The daily limit is a number, 1 or more.".takeIf { most.isNotBlank() && (most.trim().toIntOrNull() ?: 0) < 1 },
        "How many at once is a number from 2 to $MOST_TOGETHER.".takeIf { together == Together.Several && several.trim().toIntOrNull() !in 2..MOST_TOGETHER },
    )
}

fun draftOf(rule: AutoRule): RuleDraft {
    val (together, several) = when (val most = rule.atOnce ?: 1) {
        1 -> Together.One to "2"
        0 -> Together.All to "2"
        else -> Together.Several to "$most"
    }
    val bare = RuleDraft(rule, rule.name, rule.on, emptyList(), emptyList(), rule.start, rule.once, rule.until, rule.most?.toString().orEmpty(), rule.wait ?: 0, together, several, rows = 0)
    val tested = rule.`when`.fold(bare, RuleDraft::addTest)
    return rule.`do`.fold(tested, RuleDraft::addAct)
}

fun newDraft(): RuleDraft = draftOf(AutoRule(start = AUTO_START))

private fun AutoAct.trimmed(): AutoAct = copy(cwd = cwd?.trim()?.ifEmpty { null })

private fun AutoAct.missing(): List<String> = when (act) {
    ACT_RUN -> listOfNotNull(NO_MACHINE.takeIf { node.isNullOrEmpty() }, "Type the command to run.".takeIf { args.isEmpty() })
    ACT_PROMPT -> listOfNotNull(NO_SESSION.takeIf { pane.isNullOrEmpty() }, "Type what to say to it.".takeIf { text.isNullOrBlank() })
    else -> emptyList()
}

const val NO_MACHINE = "Choose the machine to run on."
const val NO_SESSION = "Choose the session to prompt."
