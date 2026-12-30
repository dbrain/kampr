package dev.kampr.shared

import androidx.compose.ui.platform.UriHandler
import dev.kampr.shared.model.ForwardTarget
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.ReservedTab
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppForwards
import dev.kampr.shared.ui.AppState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val MINTED = "https://5173-haymaker.kampr.oldug.com/_kampr/open?t=tkt"

private class Tab : ReservedTab {
    val went = CopyOnWriteArrayList<String>()

    @Volatile var closed = false

    override fun go(url: String) {
        went += url
    }

    override fun close() {
        closed = true
    }
}

private class Fallback : UriHandler {
    val opened = CopyOnWriteArrayList<String>()
    override fun openUri(uri: String) {
        opened += uri
    }
}

// A browser lets a page open a tab only while it is handling the tap, and the forward's URL arrives
// a round trip later. So the tab is taken in the tap, and the answer either fills it or closes it.
class ForwardTabTest {
    private fun withForwards(status: Int, reserve: () -> ReservedTab?, block: (AppForwards, AppState) -> Unit) {
        val node = RecordingNode { _, _ -> status to if (status == 200) """{"url":"$MINTED"}""" else "" }
        node.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val prefs = MemoryPrefs()
        prefs.set("endpoint", node.base)
        prefs.set("token", "tok")
        val app = AppState(scope, KamprStore(), prefs, null, NoPush())
        try {
            block(AppForwards(app, enabled = true, reserve = reserve), app)
        } finally {
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun aTabTakenInTheTapIsPointedAtTheForwardAndTheBrowserIsNotAskedAgain() {
        val tab = Tab()
        val browser = Fallback()
        withForwards(200, { tab }) { forwards, _ ->
            forwards.open(ForwardTarget("01JB", 5173), browser)
            runBlocking { until("the tab to be pointed at the forward") { tab.went.isNotEmpty() } }
            assertEquals(listOf(MINTED), tab.went.toList())
            assertTrue(browser.opened.isEmpty(), "a second tab was opened: ${browser.opened}")
            assertTrue(!tab.closed)
        }
    }

    @Test
    fun aRefusedForwardClosesTheTabItTookAndSaysWhy() {
        val tab = Tab()
        val browser = Fallback()
        withForwards(403, { tab }) { forwards, app ->
            forwards.open(ForwardTarget("01JB", 5173), browser)
            runBlocking { until("the tab to close") { tab.closed } }
            assertTrue(tab.went.isEmpty())
            assertTrue(browser.opened.isEmpty())
            assertContains(app.note?.message.orEmpty(), "read-only")
            assertTrue(app.note?.refused == true)
        }
    }

    @Test
    fun whereNoTabCanBeTakenTheForwardOpensTheWayEveryOtherLinkDoes() {
        val browser = Fallback()
        withForwards(200, { null }) { forwards, _ ->
            forwards.open(ForwardTarget("01JB", 5173), browser)
            runBlocking { until("the browser to open the forward") { browser.opened.isNotEmpty() } }
            assertEquals(listOf(MINTED), browser.opened.toList())
        }
    }
}
