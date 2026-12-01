package dev.kampr.shared.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Worktree

private const val DIRTY = "worktree_dirty"

// The worktrees of the repository typed, and the one being removed. The reply names no repository,
// so only the rid says it answers the one asked about now.
@Stable
internal class WorktreeList {
    var trees by mutableStateOf<List<Worktree>?>(null)
        private set
    var refusal by mutableStateOf<String?>(null)
        private set
    var removing by mutableStateOf<Worktree?>(null)
        private set

    // The node's count of what a removal would lose, once it has refused one.
    var dirty by mutableStateOf<String?>(null)
        private set
    var revision by mutableIntStateOf(0)
        private set

    // The one the node was told to remove and has not answered for, which can take minutes: the page
    // it was confirmed on may have been left by then.
    var going by mutableStateOf<Worktree?>(null)
        private set
    private var asks = 0
    private var removals = 0

    fun ask(): String = "worktrees-${++asks}"

    fun askRemoval(): String {
        going = removing
        return "worktree-removal-${++removals}"
    }

    // The socket it was sent on has gone, and its answer with it.
    fun unanswered() {
        going = null
    }

    // Where git is asked about a worktree that is not there to be asked in.
    val repository: String? get() = trees?.firstOrNull { it.main }?.path

    fun reset() {
        trees = null
        refusal = null
    }

    fun remove(tree: Worktree?) {
        removing = tree
        dirty = null
    }

    fun listed(ack: ServerMsg.Managed) {
        if (ack.rid != "worktrees-$asks") return
        refusal = (ack.message ?: ack.code).takeUnless { ack.ok }
        trees = ack.worktrees.orEmpty()
    }

    // What to say of it, when that is not a second question.
    fun removed(ack: ServerMsg.Managed): String? {
        if (ack.rid != "worktree-removal-$removals") return null
        val asked = removing != null && removing == going
        going = null
        if (asked && !ack.ok && ack.code == DIRTY && dirty == null) {
            dirty = ack.message ?: "This worktree has changes that removing it would lose."
            return null
        }
        if (asked) remove(null)
        revision++
        return (ack.message ?: ack.code).takeUnless { ack.ok }
    }
}

@Composable
internal fun WorktreeRows(list: WorktreeList, asked: Boolean, onOpen: (Worktree) -> Unit, removable: Boolean) {
    val tokens = Kampr.tokens
    val trees = list.trees
    val refusal = list.refusal
    Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
        when {
            !asked -> KText("Type a repository to see its worktrees.", tokens.type.captionSmall, tokens.color.mute)

            refusal != null -> KText(refusal, tokens.type.captionSmall, tokens.color.blocked, maxLines = 3)

            trees == null -> KText("Looking for worktrees…", tokens.type.captionSmall, tokens.color.mute)

            else -> for (tree in trees) {
                val name = worktreeName(tree)
                val going = tree == list.going
                SheetCard(
                    icon = KamprIcons.branch,
                    iconTint = tokens.color.dim,
                    title = name,
                    subtitle = listOfNotNull(
                        "Removing $name…".takeIf { going },
                        "the repository".takeIf { tree.main },
                        "directory already gone".takeIf { tree.gone },
                        "open".takeIf { tree.open != null },
                        "changed files".takeIf { tree.dirty },
                        looseCommits(tree),
                        tree.path,
                    ).joinToString(" · "),
                    compact = true,
                    onClick = { onOpen(tree) }.takeUnless { tree.gone || going },
                    label = "Open worktree $name",
                    trailing = if (tree.main || !removable) {
                        null
                    } else {
                        (
                            {
                                GlyphAction(KamprIcons.forget, "Remove worktree $name", tokens.color.dim, TOUCH) { list.remove(tree) }
                            }
                            )
                    },
                )
            }
        }
    }
}

@Composable
internal fun ColumnScope.RemoveWorktreePage(
    tree: Worktree,
    dirty: String?,
    going: Boolean,
    herdr: Boolean,
    compact: Boolean,
    onBack: () -> Unit,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) = ConfirmPage(
    title = if (dirty == null) "Remove this worktree?" else "Remove it and lose its changes?",
    subject = worktreeName(tree),
    detail = dirty ?: buildString {
        if (tree.gone) {
            append("The directory ${tree.path} is already gone; this takes git's record of it away.")
        } else {
            append("Deletes ${tree.path}.")
        }
        tree.ignored?.let { append(" Also deletes ignored files: $it.") }
        if (tree.branch != null) append(" The branch stays.")
        if (herdr && tree.open != null && !tree.gone) append(" Its herdr workspace closes with it.")
    },
    confirm = when {
        going -> "Removing…"
        dirty == null -> "Remove worktree"
        else -> "Remove and lose changes"
    },
    enabled = !going,
    compact = compact,
    onBack = onBack,
    onDismiss = onDismiss,
    onConfirm = onConfirm,
)

private fun looseCommits(tree: Worktree): String? = when (tree.commits) {
    0 -> null
    1 -> "1 commit on no branch"
    else -> "${tree.commits} commits on no branch"
}

private fun worktreeName(tree: Worktree): String = tree.branch ?: tree.path.substringAfterLast('/')
