package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.platform.LocalUriHandler
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.wire.PullRequest
import kotlinx.coroutines.delay

private const val EVERY_MS = 120_000L

@Composable
internal fun PullsRoute(state: AppState, herd: Herd, now: Double) {
    val status = LocalConnectionStatus.current
    val browser = LocalUriHandler.current
    val book = state.pulls
    DisposableEffect(state) {
        state.pullsPage(true)
        onDispose { state.pullsPage(false) }
    }
    AskWhileShown(status is ConnectionStatus.Live && LocalLooking.current.shown && !state.pushesPulls) { book.ask() }
    PullsScreen(
        book,
        herd.nodes.associate { it.id to it.name },
        now,
        PullsActions(
            onClose = state::closePulls,
            onRefresh = { book.ask(fresh = true) }.takeIf { status is ConnectionStatus.Live },
            onOpen = { row ->
                httpsUrl(row.url)?.let {
                    browser.openUri(it)
                    book.see(row)
                }
            },
            onNotify = book::notify.takeIf { !state.store.readOnly },
            onAutomate = { row: PullRequest -> state.automate(row.url) }.takeIf { state.automates },
            onSession = state::openPane,
            sessions = herd::sessionsOf,
        ),
    )
}

// One that has gone since the hub looked has nowhere to lead.
internal fun Herd.sessionsOf(row: PullRequest): List<PullSession> = row.panes.mapNotNull { id ->
    val pane = panes.firstOrNull { it.id == id } ?: return@mapNotNull null
    PullSession(id, paneTitle(pane), nodes.firstOrNull { it.id == pane.nodeId }?.name.orEmpty())
}

@Composable
internal fun AskWhileShown(shown: Boolean, every: Long = EVERY_MS, ask: () -> Unit) {
    val asking = rememberUpdatedState(ask)
    LaunchedEffect(shown) {
        while (shown) {
            asking.value()
            delay(every)
        }
    }
}
