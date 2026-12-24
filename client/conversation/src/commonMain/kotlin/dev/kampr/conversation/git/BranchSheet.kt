package dev.kampr.conversation.git

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.RepoSummary
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BottomSheet
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KField
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.MenuRow
import dev.kampr.shared.ui.SheetHeader
import dev.kampr.shared.ui.TOUCH
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.touchable

// One field finds a branch and names a new one.
@Composable
internal fun BranchSheet(repo: RepoSummary, breakpoint: Breakpoint, onSwitch: (branch: String, create: Boolean) -> Unit, onDismiss: () -> Unit) {
    val tokens = Kampr.tokens
    var typed by remember { mutableStateOf("") }
    val name = typed.trim()
    val found = repo.branches.filter { name.isEmpty() || it.name.contains(name, ignoreCase = true) }
    val fresh = name.isNotEmpty() && repo.branches.none { it.name == name }
    BottomSheet(breakpoint, onDismiss) {
        SheetHeader("Branches", "On ${branchName(repo)}", null, onDismiss, dismiss = "Close branches")
        KField("Find a branch, or name a new one", typed, Modifier.padding(horizontal = 20.dp, vertical = 6.dp), label = "Branch name", onSubmit = {
            val exact = it.trim()
            if (exact.isNotEmpty()) onSwitch(exact, repo.branches.none { branch -> branch.name == exact })
        }) { typed = it }
        if (fresh) MenuRow("Create $name from here", { onSwitch(name, true) }, icon = KamprIcons.plus)
        LazyColumn(Modifier.fillMaxWidth().heightIn(max = 420.dp).padding(bottom = 14.dp)) {
            items(found, key = { it.name }) { branch ->
                Row(
                    Modifier.fillMaxWidth().touchable(TOUCH)
                        .action(if (branch.current) "On ${branch.name}" else "Switch to ${branch.name}", { if (branch.current) onDismiss() else onSwitch(branch.name, false) }, selected = branch.current)
                        .padding(horizontal = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    IconGlyph(if (branch.current) KamprIcons.done else KamprIcons.branch, 15.dp, if (branch.current) tokens.color.accent else tokens.color.mute)
                    KText(branch.name, tokens.type.body, tokens.color.text, Modifier.weight(1f))
                    branch.upstream?.let { KText(it, tokens.type.micro, tokens.color.mute, Modifier.weight(0.6f, fill = false)) }
                }
            }
        }
    }
}
