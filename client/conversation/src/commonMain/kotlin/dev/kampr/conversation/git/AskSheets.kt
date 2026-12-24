package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BottomSheet
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LabelText
import dev.kampr.shared.ui.LabelledField
import dev.kampr.shared.ui.SheetActions
import dev.kampr.shared.ui.SheetHeader
import dev.kampr.shared.ui.Toggle

@Composable
internal fun DiscardSheet(asked: Discarding, breakpoint: Breakpoint, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    val tokens = Kampr.tokens
    BottomSheet(breakpoint, onDismiss, wideWidth = 460.dp) {
        SheetHeader(asked.what, null, null, onDismiss, dismiss = "Keep the changes")
        KText(asked.warning, tokens.type.caption, tokens.color.dim, Modifier.padding(horizontal = 20.dp), maxLines = 6)
        SheetActions("Discard", onConfirm, onCancel = onDismiss, danger = true)
    }
}

@Composable
internal fun PullRequestSheet(repo: RepoSummary, breakpoint: Breakpoint, onOpen: (title: String, body: String, draft: Boolean, base: String?) -> Unit, onDismiss: () -> Unit) {
    val tokens = Kampr.tokens
    val title = rememberTextFieldState(repo.log.firstOrNull()?.subject.orEmpty())
    val body = rememberTextFieldState()
    val base = rememberTextFieldState()
    var draft by remember { mutableStateOf(false) }
    BottomSheet(breakpoint, onDismiss, wideWidth = 560.dp) {
        SheetHeader("Open a pull request", "From ${branchName(repo)}", null, onDismiss, dismiss = "Close the pull request")
        Column(Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            LabelledField("Title", "What it does", title)
            Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
                LabelText("Description", tokens.type.micro, tokens.color.mute)
                TextArea("Why, and what to look at", body, lines = 4..10, label = "Description")
            }
            LabelledField("Into", "The repository's default branch", base)
            Toggle(draft, "Draft", "Nobody is asked to review it yet") { draft = it }
            KText("The branch is pushed first.", tokens.type.captionSmall, tokens.color.mute)
        }
        SheetActions(
            "Open",
            { onOpen(title.text.toString().trim(), body.text.toString().trim(), draft, base.text.toString().trim().ifEmpty { null }) },
            onCancel = onDismiss,
            enabled = title.text.isNotBlank(),
            confirmLabel = "Open the pull request",
        )
    }
}
