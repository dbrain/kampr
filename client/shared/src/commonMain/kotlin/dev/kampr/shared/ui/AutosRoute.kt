package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.autoNames
import dev.kampr.shared.model.draftOf
import dev.kampr.shared.model.newDraft
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.wire.talks

private const val EVERY_MS = 30_000L

@Composable
internal fun AutosRoute(state: AppState, herd: Herd, now: Double) {
    val browser = LocalUriHandler.current
    AskWhileShown(asks(), EVERY_MS) { state.autos.ask() }
    AutosScreen(
        state.autos,
        remember(herd) { herd.autoNames() },
        now,
        AutosActions(
            onBack = { state.go(Screen.Setup) },
            onNew = { state.editRule(newDraft()) },
            onEdit = { state.editRule(draftOf(it)) },
            onPane = state::openPane,
            onUrl = { url -> httpsUrl(url)?.let(browser::openUri) },
            onStarter = { state.editRule(draftOf(it.rule)) },
        ),
    )
}

@Composable
internal fun AutoThingRoute(state: AppState, screen: Screen.Automate, herd: Herd, now: Double, breakpoint: Breakpoint) {
    AskWhileShown(asks(), EVERY_MS) {
        state.autos.ask()
        state.autos.look(screen.key)
    }
    AutoThingScreen(
        screen.key,
        state.autos,
        remember(herd) { herd.autoNames() },
        now,
        AutoThingActions(onBack = { state.go(screen.from) }, onEdit = { state.editRule(draftOf(it)) }, onPane = state::openPane),
        agentPicker(state, herd, now, breakpoint),
    )
}

@Composable
internal fun RuleEditorRoute(state: AppState, screen: Screen.RuleEditor, herd: Herd, now: Double, breakpoint: Breakpoint) {
    AskWhileShown(asks(), EVERY_MS) { state.autos.ask() }
    val draft = state.drafting
    if (draft == null) {
        LaunchedEffect(Unit) { state.go(screen.from) }
        return
    }
    RuleEditor(
        state.autos,
        draft,
        herd.orderedNodes(),
        remember(herd) { herd.autoNames() },
        now,
        RuleEditorActions(onDraft = state::draft, onPane = state::openPane, onDone = { state.go(screen.from) }),
        agentPicker(state, herd, now, breakpoint),
    )
}

@Composable
private fun asks(): Boolean = LocalConnectionStatus.current is ConnectionStatus.Live && LocalLooking.current.shown

private fun agentPicker(state: AppState, herd: Herd, now: Double, breakpoint: Breakpoint): PickPane = { onPick, onDismiss ->
    Popup(popupPositionProvider = WholeWindow, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        PanePicker(
            herd,
            state.sessions.sections,
            state.sessions::heat,
            now,
            breakpoint,
            title = "Choose a session",
            subtitle = "The agent this is typed to",
            empty = "No agent is open anywhere",
            offers = { it.talks },
            spoken = { "Choose $it" },
            onPick,
            onDismiss,
        )
    }
}
