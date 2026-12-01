package dev.kampr.shared

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.ui.BrowserBack
import kotlinx.browser.window
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.test.runTest
import org.w3c.dom.events.Event
import kotlin.coroutines.resume
import kotlin.test.Test
import kotlin.test.assertEquals

private suspend fun nextPopstate() = suspendCancellableCoroutine { done ->
    lateinit var once: (Event) -> Unit
    once = {
        window.removeEventListener("popstate", once)
        done.resume(Unit)
    }
    window.addEventListener("popstate", once)
}

private fun armed(): Boolean = (window.history.state as? JsString)?.toString() == "kampr-back"

// The report: back in a browser tab left Kampr with a file open. Driven through the page's real
// History, because a popstate arriving after the traversal rather than during it is the whole point.
class BrowserBackButtonTest {
    @Test
    fun theBrowsersBackButtonDoesTheAppsBackAndLeavesOnlyFromTheRoot() = runTest {
        var depth by mutableIntStateOf(0)
        var backs = 0
        val page = HandDrivenPage(this) {
            BrowserBack(wanted = { depth > 0 }, back = {
                backs++
                depth--
            })
        }
        try {
            page.settle()
            val base = window.history.length
            assertEquals(false, armed(), "nothing to go back to, so nothing pushed")

            depth = 2
            page.settle()
            assertEquals(base + 1, window.history.length)
            assertEquals(true, armed())

            window.history.back()
            nextPopstate()
            page.settle()
            assertEquals(1, depth, "the browser's back did not reach the app")
            assertEquals(true, armed(), "still somewhere to go, so the next back has to be caught too")

            window.history.back()
            nextPopstate()
            page.settle()
            assertEquals(0, depth)
            assertEquals(false, armed(), "at the root the next browser back must leave")

            depth = 1
            page.settle()
            assertEquals(true, armed())
            depth = 0
            val stepped = launch { nextPopstate() }
            page.settle()
            stepped.join()
            page.settle()
            assertEquals(false, armed(), "an in-app back to the root has to give the arm back")
            assertEquals(2, backs, "giving the arm back is not itself a back")
        } finally {
            page.close()
        }
    }
}
