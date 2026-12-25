package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.ExperimentalComposeRuntimeApi
import androidx.compose.runtime.RecomposeScope
import androidx.compose.runtime.currentComposer
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.tooling.CompositionObserver
import androidx.compose.runtime.tooling.ObservableComposition
import androidx.compose.runtime.tooling.setObserver
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppScaffold
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AuthSurface
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.NoMosaic
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import java.util.concurrent.ConcurrentHashMap
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val MACHINES = 2
private const val PANES_EACH = 6
private const val T0 = 1_796_000_000_000.0

private const val GREETING = """{"t":"hello","protocol":1,"node_id":"01JA","node_name":"desk","build":"test",""" +
    """"role":"full","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private val HERD_FRAME = run {
    val ids = (0 until MACHINES).map { "01J$it" }
    val nodes = ids.mapIndexed { i, id -> """{"id":"$id","name":"machine$i","kind":"${if (i == 0) "local" else "peer"}"}""" }
    val panes = ids.flatMap { id ->
        (0 until PANES_EACH).map { p ->
            """{"id":"$id/w$p:p1","node_id":"$id","workspace":"ws$p","agent_status":"${if (p == 0) "blocked" else "working"}",""" +
                """"updated_at":"2026-12-01T10:0$p:00Z"}"""
        }
    }
    """{"t":"herd","nodes":[${nodes.joinToString(",")}],"panes":[${panes.joinToString(",")}]}"""
}

private val ABOVE_THE_ROW = setOf("AppScaffold", "ScaffoldBody", "HerdPortrait", "HerdSidebar", "GroupBody", "NodeHeader")
private val ABOVE_THE_HEADER = ABOVE_THE_ROW - "NodeHeader" + setOf("PaneItem", "PaneRow")

private val QUIET_AUTH = AuthSurface(null, emptyList(), null, null, null, {}, {}, {}, {})

// Which composable each recomposed scope belongs to, off the stack at the moment it is entered:
// the observer is called from inside the function whose scope it is.
@OptIn(ExperimentalComposeRuntimeApi::class)
private class Entries : CompositionObserver {
    val entered: MutableSet<String> = ConcurrentHashMap.newKeySet()
    override fun onBeginComposition(composition: ObservableComposition) = Unit
    override fun onScopeEnter(scope: RecomposeScope) {
        Thread.currentThread().stackTrace
            .firstOrNull { it.className.startsWith("dev.kampr.") && it.className != Entries::class.java.name }
            ?.let { entered += it.methodName.substringBefore('-') }
    }
    override fun onReadInScope(scope: RecomposeScope, value: Any) = Unit
    override fun onScopeExit(scope: RecomposeScope) = Unit
    override fun onEndComposition(composition: ObservableComposition) = Unit
    override fun onScopeInvalidated(scope: RecomposeScope, value: Any?) = Unit
    override fun onScopeDisposed(scope: RecomposeScope) = Unit
}

// The ping goes every ten seconds and the clock ticks every twenty, and both were read at the
// app's root: each one re-ran the herd's read-done copy and the triage sort, and recomposed every
// row of every machine to change one latency figure or a handful of "2m ago" labels.
@OptIn(ExperimentalTestApi::class, ExperimentalComposeRuntimeApi::class)
class QuietRootTest {
    @Test
    fun aPingAndAClockTickRecomposeOnlyWhatShowsThem() {
        for (breakpoint in listOf(Breakpoint.Portrait, Breakpoint.Desktop)) {
            val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
            val store = KamprStore()
            store.accept(Wire.decode(GREETING) ?: error("undecodable hello"))
            store.accept(Wire.decode(HERD_FRAME) ?: error("undecodable herd"))
            val app = AppState(scope, store, MemoryPrefs().apply { set("sessions.view", "machines") }, null, NoPush()).apply { go(Screen.Herd) }
            val entries = Entries()
            var now by mutableStateOf(T0)
            val size = if (breakpoint == Breakpoint.Desktop) 1400.dp to 900.dp else 411.dp to 914.dp
            try {
                runComposeUiTest {
                    setContent {
                        val composition = currentComposer.composition
                        DisposableEffect(composition) {
                            val handle = checkNotNull(composition.setObserver(entries)) { "this composition cannot be observed" }
                            onDispose { handle.dispose() }
                        }
                        CompositionLocalProvider(LocalTokens provides phoneTokens(), LocalSafeArea provides BARS) {
                            Box(Modifier.size(size.first, size.second)) {
                                AppScaffold(app, breakpoint, BlankSurfaces, NoMosaic, { now }, QUIET_AUTH, ConnectionStatus.Live("full"), null)
                            }
                        }
                    }
                    waitForIdle()

                    entries.entered.clear()
                    store.recordRtt(31.0)
                    waitForIdle()
                    val ping = entries.entered.toSet()
                    assertTrue("NodeHeader" in ping, "$breakpoint: the ping was never redrawn, so this measured nothing")
                    assertEquals(emptySet(), ping intersect ABOVE_THE_HEADER, "$breakpoint: a ping recomposed more than the machine headers")

                    entries.entered.clear()
                    now += 20_000.0
                    waitForIdle()
                    val tick = entries.entered.toSet()
                    assertTrue("PaneItem" in tick, "$breakpoint: the clock tick was never redrawn, so this measured nothing")
                    assertEquals(emptySet(), tick intersect ABOVE_THE_ROW, "$breakpoint: a clock tick recomposed more than the rows that show an age")
                }
            } finally {
                scope.cancel()
            }
        }
    }
}
