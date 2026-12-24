package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import dev.kampr.shared.net.RepoHead

// The repository a pane is working in, which its node knows and the herd does not carry. Null
// until it answers and where there is none. `again` asks once more.
@Composable
fun rememberRepoHead(pane: String, cwd: String?, again: Any? = null): RepoHead? {
    val io = LocalPaneIo.current
    var head by remember(pane, cwd) { mutableStateOf<RepoHead?>(null) }
    LaunchedEffect(pane, cwd, again) {
        if (cwd == null || io.readOnly) return@LaunchedEffect
        head = io.repoOf(pane, cwd)
    }
    return head
}
