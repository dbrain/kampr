package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.ui.AppManage
import dev.kampr.shared.ui.AppPaneIo
import dev.kampr.shared.ui.AppScaffold
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.AuthSurface
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.NoMosaic
import dev.kampr.shared.ui.Sheet
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals

private const val PANE = "01JA/w1:p1"
private const val REVIEW = "Review the changes in the repository this pane is working in"

private val AUTH = AuthSurface(null, emptyList(), null, null, null, {}, {}, {}, {})

@OptIn(ExperimentalTestApi::class)
class ReviewEntryTest {
    private fun actions(repo: String, block: ComposeUiTest.(AppState, RecordingNode) -> Unit) {
        val node = RecordingNode { _, _ -> 200 to """{"path":"/r/src","entries":[]$repo}""" }
        node.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val store = KamprStore()
        for (frame in listOf(
            """{"t":"hello","protocol":1,"node_id":"01JA","node_name":"a","build":"test","role":"full","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}""",
            """{"t":"herd","nodes":[{"id":"01JA","name":"a","kind":"local"}],"panes":[{"id":"$PANE","node_id":"01JA","cwd":"/r/src","agent":"claude"}]}""",
        )) {
            store.accept(Wire.decode(frame) ?: error(frame))
        }
        val prefs = MemoryPrefs()
        prefs.set("endpoint", node.base)
        prefs.set("token", "tok")
        val app = AppState(scope, store, prefs, null, NoPush())
        try {
            runComposeUiTest {
                setContent {
                    CompositionLocalProvider(
                        LocalTokens provides phoneTokens(),
                        LocalSafeArea provides BARS,
                        LocalManage provides AppManage(app),
                        LocalPaneIo provides AppPaneIo(app),
                    ) {
                        Box(Modifier.size(411.dp, 914.dp)) { AppScaffold(app, Breakpoint.Portrait, BlankSurfaces, NoMosaic, { 0.0 }, AUTH, ConnectionStatus.Live("full"), null) }
                    }
                }
                app.openSheet(Sheet.Actions(PANE))
                waitUntil("the folder is asked for", 10_000) { node.asked.isNotEmpty() }
                block(app, node)
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun aPaneInARepositoryOffersItsChangesForReview() = actions(""","repo":{"root":"/r","branch":"it"}""") { app, _ ->
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(REVIEW).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription(REVIEW).performScrollTo().performClick()
        waitForIdle()
        assertEquals(listOf<FilesPlace>(FilesPlace.Repo("01JA", PANE, "/r")), app.files)
    }

    @Test
    fun aPaneInNoRepositoryIsNotOfferedOne() = actions("") { _, _ ->
        waitForIdle()
        assertEquals(0, onAllNodesWithContentDescription(REVIEW).fetchSemanticsNodes().size)
    }
}
