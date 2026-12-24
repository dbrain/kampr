package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.push.PushPlatform
import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.Shown
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import java.util.concurrent.ConcurrentHashMap
import kotlin.test.Test
import kotlin.test.assertEquals

private const val SECRET = "q3J9xV0bT6kZ2mWn8pLr4sYc1dEf7gHa5uIo0jKl9zX"

private class OpenShade : Shade {
    val shown: MutableMap<String, Shown> = ConcurrentHashMap()
    override val takesWords = true
    override val inFront = false
    override val trays = false

    override fun show(slot: String, shown: Shown) {
        this.shown[slot] = shown
    }

    override fun close(slot: String) {
        shown.remove(slot)
    }
}

private class DeskPush(override val shade: Shade) : PushPlatform by NoPush()

private const val QUESTION = """{"t":"notice","note":{"v":6,"kind":"blocked","title":"claude needs you","body":"Which fruit?","tag":"kampr.blocked","count":1,"pane":"n/w1:p1","panes":[{"pane":"n/w1:p1"}],"alert":true,"answer":{"id":"toolu_1","options":[{"key":"2","label":"Pear"},{"key":"3","label":"Type something","text":true}]}}}"""

private const val APPROVAL = """{"t":"notice","note":{"v":6,"kind":"approval","title":"claude asks","body":"cargo test","tag":"kampr.approval","count":1,"panes":[{"pane":"01A"}],"alert":true,"approval":"01A","answer":{"id":"01A","options":[{"key":"allow","label":"Allow"}]}}}"""

class NoticeAnswerTest {
    @Test
    fun aPressOnANoticeReachesTheNodeByTheQuestionsIdAndSaysWhenItWasNotTaken() {
        val node = RecordingNode { _, path ->
            when (path) {
                "/api/answer" -> 409 to """{"error":"that question has already been answered"}"""
                else -> 200 to "{}"
            }
        }
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        val shade = OpenShade()
        try {
            runBlocking {
                val store = KamprStore()
                val app = AppState(scope, store, MemoryPrefs(), Endpoint(node.base, "kmp_tok", SECRET), DeskPush(shade))
                until("the notice to be shown") {
                    store.accept(requireNotNull(Wire.decode(QUESTION)))
                    "kampr.blocked" in shade.shown
                }
                shade.shown.getValue("kampr.blocked").onChoice("3", "a fig")
                until("the refusal to be said") { "kampr.blocked.failed" in shade.shown }
                val answer = node.asked.single { it.path == "/api/answer" }
                assertEquals("""{"pane":"n/w1:p1","id":"toolu_1","key":"3","text":"a fig"}""", answer.body)
                assertEquals("Bearer kmp_tok", answer.headers["authorization"])
                assertEquals(SECRET, answer.headers["x-kampr-gate"])
                val failed = shade.shown.getValue("kampr.blocked.failed")
                assertEquals("Not answered: claude needs you", failed.title)
                assertEquals("that question has already been answered", failed.body)

                store.accept(requireNotNull(Wire.decode(APPROVAL)))
                until("the approval to be shown") { "kampr.approval" in shade.shown }
                shade.shown.getValue("kampr.approval").onChoice("allow", null)
                until("the approval to be sent") { node.asked.any { it.path == "/api/approve" } }
                assertEquals("""{"id":"01A","decision":"allow"}""", node.asked.single { it.path == "/api/approve" }.body)

                shade.shown.clear()
                app.notices?.turn(false)
                store.accept(requireNotNull(Wire.decode(QUESTION)))
                Thread.sleep(300)
                assertEquals(emptySet(), shade.shown.keys.toSet())
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }
}
