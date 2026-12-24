package dev.kampr.conversation

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.git.HunkVerb
import dev.kampr.conversation.git.counted
import dev.kampr.shared.net.RepoHead
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.CloseAction
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.nodeOfPane
import dev.kampr.shared.ui.rememberRepoHead

fun reviewable(head: RepoHead): String? = listOfNotNull(
    "${counted(head.changed, "file")} changed".takeIf { head.changed > 0 },
    "${counted(head.ahead, "commit")} not pushed".takeIf { head.ahead > 0 },
).joinToString(" · ").ifEmpty { null }

// What there is to review where the agent is working, once it has stopped. Asked again when it does,
// and when whatever was over the conversation goes, which may have committed all of it.
@Composable
internal fun ReviewStrip(pane: String, cwd: String?, quiet: Boolean) {
    val head = rememberRepoHead(pane, cwd, quiet to LocalCovered.current) ?: return
    var putAway by remember(pane) { mutableStateOf<String?>(null) }
    val words = reviewable(head)
    if (!quiet || words == null || words == putAway) return
    val tokens = Kampr.tokens
    val open = LocalOpenPlace.current
    val safe = LocalSafeArea.current
    Row(Modifier.fillMaxWidth().absolutePadding(left = 16.dp + safe.left, right = 6.dp + safe.right), verticalAlignment = Alignment.CenterVertically) {
        KText(words, tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f))
        HunkVerb("Review changes", "Review changes, $words", tokens.color.accent) { open(FilesPlace.Repo(nodeOfPane(pane), pane, head.root)) }
        CloseAction("Put the offer to review away", { putAway = words }, target = LANDSCAPE_TOUCH)
    }
}
