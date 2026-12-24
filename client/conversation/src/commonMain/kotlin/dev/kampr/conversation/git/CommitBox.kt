package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.files.splitCommit
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Chip
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PrimaryAction
import dev.kampr.shared.ui.edgeTop
import dev.kampr.shared.wire.GitOp
import kotlinx.coroutines.launch

// The message of a commit as `git show --format=fuller` prints it: four spaces in, after the first
// blank line.
fun messageOf(shown: String): String = splitCommit(shown).header.lines()
    .dropWhile { it.isNotEmpty() }
    .takeWhile { it.isEmpty() || it.startsWith("    ") }
    .joinToString("\n") { it.removePrefix("    ") }
    .trim()

@Composable
internal fun CommitBox(anchor: String, repo: RepoSummary, work: RepoWork, message: TextFieldState, atFoot: Boolean) {
    if (!work.can(GitOp.COMMIT)) return
    val tokens = Kampr.tokens
    val safe = LocalSafeArea.current
    val io = LocalPaneIo.current
    val scope = rememberCoroutineScope()
    var amend by rememberSaveable { mutableStateOf(false) }
    val last = repo.log.firstOrNull()
    val staged = repo.changes.count { entry -> entriesOf(listOf(entry)).any { it.area == Area.Staged } }
    val ready = message.text.isNotBlank() && (staged > 0 || amend || repo.doing != null) && work.busy == null

    fun commit() {
        if (!ready) return
        work.commit(message.text.toString().trim(), amend) {
            message.clearText()
            amend = false
        }
    }

    // Amending replaces the message whole, so the whole of the old one is what it starts from.
    fun toggle() {
        amend = !amend
        if (!amend || message.text.isNotBlank() || last == null) return
        scope.launch {
            val shown = (io.attachment(anchor, commitAttachmentId(repo.root, last.sha)) as? AttachmentBytes.Ok)?.bytes?.decodeToString()
            val whole = shown?.let(::messageOf).orEmpty().ifEmpty { last.subject }
            if (amend && message.text.isBlank()) message.setTextAndPlaceCursorAtEnd(whole)
        }
    }

    Column(
        Modifier.fillMaxWidth().background(tokens.color.bar).edgeTop()
            .absolutePadding(left = 12.dp + safe.left, right = 12.dp + if (atFoot) safe.right else 0.dp, top = 10.dp, bottom = 10.dp + safe.bottom),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        TextArea("Commit message", message, onSubmit = ::commit)
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            if (last != null) Chip("Amend ${last.short}", amend, ::toggle, label = "Amend the last commit, ${last.subject}")
            Spacer(Modifier.weight(1f))
            val words = when {
                amend -> "Amend"
                staged > 0 -> "Commit ${counted(staged, "file")}"
                else -> "Commit"
            }
            PrimaryAction(words, ::commit, Modifier.widthIn(min = 132.dp), style = tokens.type.buttonSmall, vertical = 11.dp, enabled = ready)
        }
    }
}
