package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.SectionLabel
import dev.kampr.shared.model.PullFact
import dev.kampr.shared.model.PullLook
import dev.kampr.shared.model.name
import dev.kampr.shared.model.standing
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.plainText

// The branch's pull request over its changes, and why it is not known where nobody can read it.
@Composable
internal fun PullEntry(look: PullLook, onOpen: () -> Unit) {
    val tokens = Kampr.tokens
    // A row of no height is not one the list holds its place by.
    if (look.pull == null && look.failed == null) return Box(Modifier.height(1.dp))
    Column(Modifier.fillMaxWidth()) {
        SectionLabel("Pull request")
        val pull = look.pull
        if (pull == null) {
            KText(look.failed.orEmpty(), tokens.type.captionSmall, tokens.color.mute, Modifier.padding(vertical = 4.dp), maxLines = 4)
            return@Column
        }
        val title = plainText(pull.title)
        val facts = pull.standing()
        Row(
            Modifier.fillMaxWidth().touchable()
                .action((listOf("Pull request ${pull.name}", title) + facts.map { it.text }).joinToString(", "), onOpen)
                .padding(horizontal = 4.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                KText("${pull.name} $title", tokens.type.caption, tokens.color.text, maxLines = 2)
                Facts(facts)
            }
            IconGlyph(KamprIcons.chevronRight, 13.dp, tokens.color.mute)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun Facts(facts: List<PullFact>) {
    val tokens = Kampr.tokens
    FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        for (fact in facts) KText(fact.text, tokens.type.captionSmall, if (fact.bad) tokens.color.blocked else tokens.color.mute)
    }
}
