package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals

private const val PANE = "n1/w1:p1"

private fun herd(status: String) = ServerMsg.Herd(
    listOf(NodeInfo("n1", "box", kind = "local", online = true)),
    listOf(PaneInfo(id = PANE, nodeId = "n1", workspace = "plan", agent = "claude", agentStatus = status, cols = 80, rows = 24)),
)

private fun question(id: String?, text: String = "Approve this plan?") = ServerMsg.Pending(PANE, text, emptyList(), "hook", id = id, kind = "plan")

private fun withApp(prefs: MemoryPrefs = MemoryPrefs(), body: (AppState, KamprStore) -> Unit) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
    try {
        val store = KamprStore()
        body(AppState(scope, store, prefs, null), store)
    } finally {
        scope.cancel()
    }
}

// A plan the operator means to read slowly is still a blocked agent, so the pane keeps its blocked
// mark; what goes is the question on What happened, and only until the agent asks something else.
class TriageDismissTest {
    @Test
    fun aDismissedQuestionLeavesTheTriageButNotTheBlockedPane() = withApp { app, store ->
        store.accept(herd("blocked"))
        store.accept(question("plan_1"))
        app.dismiss(app.triage().single())
        assertEquals(emptyList(), app.triage())
        assertEquals(listOf(PANE), store.blocked().map { it.id }, "the pane itself stopped reading as blocked")
    }

    @Test
    fun aDismissalOutlivesTheAppAndAReconnect() {
        val prefs = MemoryPrefs()
        withApp(prefs) { app, store ->
            store.accept(herd("blocked"))
            store.accept(question("plan_1"))
            app.dismiss(app.triage().single())
        }
        withApp(prefs) { app, store ->
            store.accept(herd("blocked"))
            assertEquals(emptyList(), app.triage(), "came back before the node republished the question")
            store.accept(question("plan_1"))
            assertEquals(emptyList(), app.triage(), "came back on a reload")
            store.markStale()
            store.accept(herd("blocked"))
            assertEquals(emptyList(), app.triage(), "came back on a reconnect")
        }
    }

    @Test
    fun itComesBackForADifferentQuestionOrTheNextBlock() {
        val cases = listOf<Pair<String, (KamprStore) -> Unit>>(
            "another question id" to { it.accept(question("plan_2")) },
            "another question without an id" to { it.accept(question(null, "Allow Bash?")) },
            "the next time it blocks" to {
                it.accept(herd("working"))
                it.accept(herd("blocked"))
            },
        )
        for ((case, next) in cases) {
            withApp { app, store ->
                store.accept(herd("blocked"))
                store.accept(question("plan_1"))
                app.dismiss(app.triage().single())
                next(store)
                assertEquals(1, app.triage().size, "stayed dismissed after $case")
            }
        }
    }
}
