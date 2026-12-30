package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.RuleDraft
import dev.kampr.shared.model.Together
import dev.kampr.shared.model.spanWord
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.AUTO_START
import dev.kampr.shared.wire.AUTO_TAP

private const val DAY = 86_400L
private val NUMBER = KeyboardOptions(keyboardType = KeyboardType.Number)
private val WAITS = listOf(60, 300, 600, 1_800, 3_600)
private val STARTS = listOf(AUTO_START to "Start by itself", AUTO_TAP to "Ask me first")
private val LASTS = listOf(DAY to "1 day", 3 * DAY to "3 days", 7 * DAY to "1 week", 30 * DAY to "30 days")

@Composable
internal fun RuleStart(draft: RuleDraft, onDraft: (RuleDraft) -> Unit) {
    PageSection("How")
    PageRow(gap = 8.dp) {
        JoinedTabs(STARTS.map { it.second }, STARTS.indexOfFirst { it.first == draft.start }, { onDraft(draft.copy(start = STARTS[it].first)) }, Modifier.fillMaxWidth(), what = "")
        if (draft.start == AUTO_TAP) Quiet("You get a notification with a Run button, and it waits in the list until you answer.")
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RuleWait(draft: RuleDraft, onDraft: (RuleDraft) -> Unit) {
    if (!draft.waits && draft.builtin) return
    PageSection("Wait until nothing has changed for")
    PageRow(gap = 8.dp) {
        if (!draft.waits) {
            Quiet("A notification of this shows how things are now, so it comes at once and goes when it is over.")
            return@PageRow
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Chip("Don't wait", draft.wait == 0, { onDraft(draft.copy(wait = 0)) })
            for (seconds in (WAITS + draft.wait).filter { it > 0 }.distinct().sorted()) {
                Chip(spanWord(seconds), draft.wait == seconds, { onDraft(draft.copy(wait = seconds)) }, label = "Wait for ${spanWord(seconds)} of quiet")
            }
        }
        if (draft.wait > 0) Quiet("When the same thing happens again the wait starts over. If it is over by the end, nothing is done.")
    }
}

@Composable
internal fun RuleTogether(draft: RuleDraft, onDraft: (RuleDraft) -> Unit) {
    PageSection("When there are several")
    PageRow(gap = 8.dp) {
        val several = "Up to ${draft.several.trim().ifEmpty { "…" }} at once"
        JoinedTabs(listOf("One at a time", several, "All at once"), draft.together.ordinal, { onDraft(draft.copy(together = Together.entries[it])) }, Modifier.fillMaxWidth(), what = "")
        when (draft.together) {
            Together.One -> Quiet("The next one starts when the one before it is done.")
            Together.Several -> KField("2", draft.several, style = Kampr.tokens.type.body, label = "How many at once", keyboard = NUMBER) { onDraft(draft.copy(several = it)) }
            Together.All -> Unit
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RuleLasts(draft: RuleDraft, now: Double, onDraft: (RuleDraft) -> Unit) {
    PageSection("For how long")
    PageRow { Toggle(draft.once, "Just once", "It is taken away after the first time.") { onDraft(draft.copy(once = it)) } }
    PageRow(gap = 8.dp) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            draft.until?.let { Chip("Until ${faceOf(it, now)}", true, {}) }
            Chip("No end", draft.until == null, { onDraft(draft.copy(until = null)) })
            for ((seconds, word) in LASTS) Chip(word, false, { onDraft(draft.copy(until = (now / 1000).toLong() + seconds)) }, label = "For $word")
        }
    }
}

@Composable
internal fun RuleMost(draft: RuleDraft, onDraft: (RuleDraft) -> Unit) {
    PageSection("At most, each day")
    PageRow {
        KField("20", draft.most, style = Kampr.tokens.type.body, label = "At most this many times a day", keyboard = NUMBER) { onDraft(draft.copy(most = it)) }
    }
}
