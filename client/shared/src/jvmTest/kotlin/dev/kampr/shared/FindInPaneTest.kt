package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.SearchKind
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.FallbackSurfaces
import dev.kampr.shared.ui.ManageLayer
import dev.kampr.shared.ui.PaneSurfaces
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.ui.SearchRow
import dev.kampr.shared.ui.Sheet
import dev.kampr.shared.wire.FindMatch
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.SearchHit
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val CLAUDE = "01JA/w2:p1"
private const val SCROLLBACK = "Find in scrollback"

private class Showing(private val terminal: Boolean) : PaneSurfaces by FallbackSurfaces {
    override fun terminalShown(paneId: String) = terminal
}

@OptIn(ExperimentalTestApi::class)
class FindInPaneTest {
    private fun withApp(block: (AppState, KamprStore) -> Unit) {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val store = KamprStore()
        store.accept(
            Wire.decode(
                """{"t":"hello","protocol":1,"node_id":"01JA","node_name":"alpha","build":"t","role":"full",""" +
                    """"caps":{"manage":true,"find":true},"security":{"tier":0,"passkeys":false}}""",
            )!!,
        )
        store.accept(
            Wire.decode(
                """{"t":"herd","nodes":[{"id":"01JA","name":"alpha","kind":"local"}],"panes":[""" +
                    """{"id":"$CLAUDE","node_id":"01JA","workspace_id":"01JA/w2","agent":"claude","converses":true,"has_conversation":true}]}""",
            )!!,
        )
        try {
            block(AppState(scope, store, MemoryPrefs(), null), store)
        } finally {
            scope.cancel()
        }
    }

    private fun ComposeUiTest.layer(app: AppState, terminal: Boolean) = setContent {
        CompositionLocalProvider(LocalTokens provides phoneTokens()) {
            Box(Modifier.size(420.dp, 900.dp)) { ManageLayer(app, app.store.herd.value, Breakpoint.Portrait, Showing(terminal)) }
        }
    }

    private fun KamprStore.history(from: Int, rows: Int) = accept(
        ServerMsg.Scrollback(
            pane = CLAUDE,
            fromTop = from,
            rows = (from until from + rows).map { RowDiff(it, listOf(Run(0, "row $it"))) },
            totalRows = rows,
            complete = true,
            capped = false,
        ),
    )

    @Test
    fun theScrollbackIsSearchedOnlyWhereTheTerminalIsOnScreen() = listOf(true, false).forEach { terminal ->
        withApp { app, _ ->
            runComposeUiTest {
                app.openPane(CLAUDE, if (terminal) PaneView.Terminal else PaneView.Conversation)
                app.openSheet(Sheet.Actions(CLAUDE))
                layer(app, terminal)
                onNodeWithText(SCROLLBACK).run { if (terminal) assertExists() else assertDoesNotExist() }
            }
        }
    }

    @Test
    fun pressingAMatchShowsItsRowWhereverTheOutputHasMovedIt() = withApp { app, store ->
        runComposeUiTest {
            app.openPane(CLAUDE, PaneView.Terminal)
            store.history(0, 100)
            app.openFind(CLAUDE, "needle")
            layer(app, terminal = true)
            store.accept(ServerMsg.Found(CLAUDE, "needle", listOf(FindMatch(60, 2, 60, 7, "a needle"), FindMatch(5_000, 0, 5_000, 5, "a deep one")), 2, 0))
            waitForIdle()
            onNodeWithContentDescription("Go to: a deep one").assertDoesNotExist()
            store.history(100, 7)
            waitForIdle()
            onNodeWithContentDescription("Go to: a needle").performClick()
            waitForIdle()
            assertEquals(FindMatch(67, 2, 67, 7, "a needle"), store.pane(CLAUDE).findAt)
            assertNull(app.findingOn, "the list stayed over the row it was asked to show")
        }
    }

    @Test
    fun aLineFoundInOutputOpensTheTerminalItIsOn() = withApp { app, _ ->
        app.openPane(CLAUDE)
        app.setPaneView(PaneView.Conversation)
        app.openHit(SearchRow(SearchKind.Output, "01JA", SearchHit(CLAUDE, "it broke"), "alpha", "claude"), "broke")
        assertEquals(PaneView.Terminal, (app.screen as Screen.Pane).view)
        assertEquals(CLAUDE, app.findingOn)
    }
}
