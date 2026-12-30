package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.withFrameNanos
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.PullLook
import dev.kampr.shared.model.PullOf
import kotlinx.coroutines.delay

const val PULL_EVERY_MS = 60_000L

// What a branch's pull request says (docs/37 §8), asked for on arrival and on coming back, and every
// minute where there is one. Null where nobody can say.
@Composable
fun rememberBranchPull(key: PullOf?, seen: Boolean): PullLook? {
    val pulls = LocalRepoDesk.current.pulls
    val asks = seen && LocalConnectionStatus.current is ConnectionStatus.Live
    if (key == null || !pulls.offered) return null
    LaunchedEffect(pulls, key, asks) {
        while (asks) {
            // A hidden tab gets no frames, so no recomposition tells it that it is hidden.
            withFrameNanos { }
            pulls.ask(key)
            do delay(PULL_EVERY_MS) while (pulls.of(key).pull == null)
        }
    }
    return pulls.of(key)
}
