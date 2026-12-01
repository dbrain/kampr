package dev.kampr.mosaic

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CommandHook
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.MosaicHost
import dev.kampr.shared.ui.PaneSurfaces

// The arrangement outlives the screen — leaving the mosaic drops the streams, not the layout.
class MosaicSurfaces : MosaicHost {
    override val available: Boolean get() = true

    internal var held: MosaicState? = null
        private set

    private fun stateFor(app: AppState): MosaicState = held ?: MosaicState(app.prefs, app.connection).also {
        it.restore()
        held = it
    }

    @Composable
    override fun Mosaic(
        state: AppState,
        breakpoint: Breakpoint,
        surfaces: PaneSurfaces,
        modifier: Modifier,
    ) {
        val mosaic = remember(state) { stateFor(state) }
        val herd by state.store.herd.collectAsState()
        val connectionStatus by state.store.status.collectAsState()
        val hello by state.store.hello.collectAsState()
        var picking by remember { mutableStateOf(false) }

        state.mosaicSeed?.let { seed ->
            LaunchedEffect(seed) {
                mosaic.arrange(seed.panes, seed.stacked)
                state.clearMosaicSeed()
            }
        }

        DisposableEffect(mosaic) {
            mosaic.attach()
            onDispose {
                mosaic.detach()
                state.showing(emptyList())
            }
        }
        // A phone's mosaic shows one or two cells, and a finish in a cell swiped past is unread.
        val showing = if (breakpoint == Breakpoint.Desktop) mosaic.panes else mosaic.shown
        LaunchedEffect(showing, mosaic.focused) { state.showing(showing, mosaic.focused) }
        LaunchedEffect(herd) { mosaic.reconcile(herd) }
        val several = mosaic.panes.size > 1
        CommandHook("pane.next", several) { mosaic.step(1) }
        CommandHook("pane.previous", several) { mosaic.step(-1) }
        CommandHook("mosaic.add", !mosaic.full) { picking = true }
        CommandHook("mosaic.remove", mosaic.focused != null) { mosaic.focused?.let(mosaic::remove) }
        CommandHook("mosaic.save", !mosaic.saved, mosaic::save)

        CompositionLocalProvider(LocalCovered provides (picking || LocalCovered.current)) {
            if (breakpoint == Breakpoint.Desktop) {
                MosaicScreen(
                    store = state.store,
                    mosaic = mosaic,
                    herd = herd,
                    connectionStatus = connectionStatus,
                    build = hello?.build,
                    surfaces = surfaces,
                    onHerd = state::back,
                    onAdd = { picking = true },
                    modifier = modifier,
                )
            } else {
                MosaicSwitcher(
                    store = state.store,
                    mosaic = mosaic,
                    herd = herd,
                    surfaces = surfaces,
                    landscape = breakpoint == Breakpoint.Landscape,
                    onHerd = state::back,
                    onAdd = { picking = true },
                    modifier = modifier,
                )
            }
        }

        if (picking) {
            PanePicker(
                herd = herd,
                breakpoint = breakpoint,
                chosen = mosaic.panes,
                full = mosaic.full,
                onPick = {
                    mosaic.add(it)
                    picking = false
                },
                onDismiss = { picking = false },
            )
        }
    }
}
