package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.push.PushPlatform
import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.Shown
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.Screen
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

private fun ruled(tag: String, more: String) = """{"t":"notice","note":{"v":7,"kind":"rule","title":"Review it","body":"klaxon#228","tag":"kampr.rule.$tag","count":1,"alert":true$more}}"""

private const val ASKS = ""","act":{"id":"01W","choices":[{"key":"run","label":"Run"},{"key":"dismiss","label":"Not now"}]}"""

class NoticeAnswerTest {
    @Test
    fun aPressOnARulesNoticeGoesToTheRuleAndNeverToAQuestionOrAnApproval() {
        val node = RecordingNode { _, path -> if (path == "/api/act") 409 to """{"error":"that is no longer waiting"}""" else 200 to "{}" }
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        val shade = OpenShade()
        try {
            runBlocking {
                val store = KamprStore()
                AppState(scope, store, MemoryPrefs(), Endpoint(node.base, "kmp_tok"), DeskPush(shade))
                val answer = ""","answer":{"id":"q","options":[{"key":"1","label":"Yes"}]}"""
                for ((tag, more) in listOf("plain" to ASKS, "pane" to ""","pane":"n/p"$ASKS$answer""", "odd" to answer)) {
                    until("the notice to be shown") {
                        store.accept(requireNotNull(Wire.decode(ruled(tag, more))))
                        "kampr.rule.$tag" in shade.shown
                    }
                    shade.shown.getValue("kampr.rule.$tag").onChoice("run", null)
                    until("the refusal to be said") { "kampr.rule.$tag.failed" in shade.shown }
                }
                assertEquals(List(2) { "/api/act" to """{"id":"01W","key":"run"}""" }, node.asked.map { it.path to it.body })
                val failed = shade.shown.getValue("kampr.rule.plain.failed")
                assertEquals("Not done: Review it" to "that is no longer waiting", failed.title to failed.body)
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun aRulesNoticeOpensItsPaneElseItsAddressElseItsScreen() {
        val scope = CoroutineScope(SupervisorJob())
        val shade = OpenShade()
        val store = KamprStore()
        val app = AppState(scope, store, MemoryPrefs(), null, DeskPush(shade))
        val opened = mutableListOf<String>()
        app.browse = { opened += it }
        val url = ""","url":"https://x.test/1""""
        val cases = listOf(
            Triple("pane", ""","pane":"n/p","screen":"pulls"$url""", Screen.Pane("n/p", PaneView.Terminal)),
            Triple("pulls", ""","screen":"pulls"""", Screen.Pulls),
            Triple("autos", ""","screen":"automations","url":"http://x.test"""", Screen.Automations),
            Triple("odd", ""","screen":"somewhere"""", Screen.Herd),
        )
        runBlocking {
            for ((tag, more, to) in cases + Triple("url", ""","screen":"pulls"$url""", null)) {
                until("the notice to be shown") {
                    store.accept(requireNotNull(Wire.decode(ruled(tag, more))))
                    "kampr.rule.$tag" in shade.shown
                }
                app.go(Screen.Fleet)
                shade.shown.getValue("kampr.rule.$tag").onOpen()
                until("$tag to open") { if (to == null) opened.isNotEmpty() else (app.screen as? Screen.Pane)?.copy(from = Screen.Herd) == to || app.screen == to }
            }
        }
        assertEquals(listOf("https://x.test/1"), opened)
        assertEquals(Screen.Fleet, app.screen)
        scope.cancel()
    }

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
