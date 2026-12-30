package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.RuleDraft
import dev.kampr.shared.model.fieldsOf
import dev.kampr.shared.model.sourceWord
import dev.kampr.shared.model.trigger
import dev.kampr.shared.model.triggerWord
import dev.kampr.shared.model.word
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.plainText
import dev.kampr.shared.wire.AutoField
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.Autos

private val CHOSEN = listOf("is" to "Is", "not" to "Is not")
private val TYPED = CHOSEN + listOf("has" to "Contains", "like" to "Is like")

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RuleTriggers(draft: RuleDraft, autos: Autos, onDraft: (RuleDraft) -> Unit) {
    val listed = autos.triggers.map { it.name to it.source } + draft.was.on.filter { autos.trigger(it) == null }.map { it to "" }
    val picked = draft.was.on.mapNotNull { autos.trigger(it)?.source }.toSet()
    PageSection("When")
    for ((source, triggers) in listed.groupBy({ it.second }, { it.first }).entries.sortedByDescending { it.key in picked }) {
        PageRow(gap = 8.dp) {
            Quiet(sourceWord(source))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (name in triggers) Chip(autos.triggerWord(name), name in draft.on, { onDraft(draft.pick(name)) })
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RuleTests(draft: RuleDraft, autos: Autos, onDraft: (RuleDraft) -> Unit) {
    val fields = autos.fieldsOf(draft.on)
    var adding by rememberSaveable { mutableStateOf(false) }
    PageSection("Only if")
    for (row in draft.tests) {
        key(row.row) { TestRow(row.test, fields, { onDraft(draft.test(row.row, it)) }) { onDraft(draft.dropTest(row.row)) } }
    }
    PageRow(gap = 8.dp) {
        if (draft.tests.isEmpty() && !adding) Quiet("No conditions: every time.")
        when {
            fields.isEmpty() -> Quiet("Choose when it starts first.")

            adding -> FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (field in fields) {
                    Chip(fields.word(field.name), false, {
                        adding = false
                        onDraft(draft.addTest(AutoTest(field.name, "is", field.values.firstOrNull().orEmpty())))
                    }, label = "Compare: ${fields.word(field.name)}")
                }
            }

            else -> AddAction("Add a condition") { adding = true }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TestRow(test: AutoTest, fields: List<AutoField>, onTest: (AutoTest) -> Unit, onDrop: () -> Unit) {
    val tokens = Kampr.tokens
    val word = fields.word(test.field)
    val values = fields.firstOrNull { it.name == test.field }?.values.orEmpty()
    val known = if (values.isEmpty()) TYPED else CHOSEN
    val hows = if (known.any { it.first == test.`is` }) known else known + (TYPED.firstOrNull { it.first == test.`is` } ?: (test.`is` to plainText(test.`is`)))
    PageRow {
        Row(verticalAlignment = Alignment.CenterVertically) {
            KText(word, tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f))
            GlyphTarget(KamprIcons.cross, "Remove the condition on $word", tokens.color.mute, onDrop, target = LANDSCAPE_TOUCH, glyph = 13.dp)
        }
        JoinedTabs(hows.map { it.second }, hows.indexOfFirst { it.first == test.`is` }, { onTest(test.copy(`is` = hows[it].first)) }, Modifier.fillMaxWidth(), what = "for $word")
        if (values.isNotEmpty() && CHOSEN.any { it.first == test.`is` }) {
            val picked = test.value.split(',').map { it.trim() }.filter { it.isNotEmpty() }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (value in (values + picked).distinct()) {
                    Chip(plainText(value), value in picked, { onTest(test.copy(value = (if (value in picked) picked - value else picked + value).joinToString(","))) }, label = "$word ${plainText(value)}")
                }
            }
        } else {
            KField(if (test.`is` == "like") "megaport/*" else "value", test.value, label = "Value for $word") { onTest(test.copy(value = it)) }
            Quiet(if (test.`is` == "like") "* stands for anything. Commas give several." else "Commas give several, and any one will do.")
        }
    }
}
