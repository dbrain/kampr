package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppRepoDesk
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.wire.GitOp
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val NODE = "01JHUB"
private const val PANE = "$NODE/w1:p1"

private fun hello(role: String) = """{"t":"hello","protocol":1,"node_id":"$NODE","node_name":"hub","build":"test","role":"$role","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private const val HERD = """{"t":"herd","nodes":[{"id":"$NODE","name":"hub","kind":"local","ops":["pane.tags","git.stage","git.commit"]}],""" +
    """"panes":[{"id":"$PANE","node_id":"$NODE","agent":"claude","cwd":"/r"}]}"""

private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.content

private fun StubNode.frames(t: String) = received.map { Wire.json.parseToJsonElement(it) as JsonObject }.filter { it.text("t") == t }

class RepoDeskTest {
    private fun live(role: String = "full", body: suspend CoroutineScope.(AppRepoDesk, StubNode, AppState) -> Unit) {
        val node = StubNode(hello(role)).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), MemoryPrefs(), null, NoPush())
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                node.push(HERD)
                until("the herd") { app.store.herd.value.panes.isNotEmpty() }
                body(AppRepoDesk(app), node, app)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun aWriteIsAnsweredByItsOwnAck() = live { desk, node, _ ->
        assertEquals(setOf("git.stage", "git.commit"), desk.offers(NODE))
        val answer = async { desk.run(GitOp.Commit(NODE, "/r", "m")) }
        until("the commit") { node.frames("manage").any { it.text("op") == "git.commit" } }
        val sent = node.frames("manage").single { it.text("op") == "git.commit" }
        node.push("""{"t":"managed","op":"git.commit","ok":true,"sha":"theirs","rid":"another"}""")
        node.push("""{"t":"managed","op":"git.commit","ok":false,"code":"git_hook","message":"no","rid":"${sent.text("rid")}"}""")
        assertEquals("git_hook" to "no", answer.await().let { it.code to it.message })
    }

    @Test
    fun aWriteTheConnectionDroppedUnderSaysSo() = live { desk, node, app ->
        val answer = async { desk.run(GitOp.Stage(NODE, "/r", listOf("a"))) }
        until("the stage") { node.frames("manage").any { it.text("op") == "git.stage" } }
        app.connection.disconnect()
        val said = answer.await()
        assertFalse(said.ok)
        assertContains(said.message.orEmpty(), "may or may not have happened")
        assertFalse(desk.send(PANE, "Review"), "a review is not given to a pane with no connection")
        assertTrue(app.store.pane(PANE).sends.all.isEmpty())
    }

    @Test
    fun aReviewGoesThePaneItsReplyPath() = live { desk, node, app ->
        assertEquals(PANE, desk.reviewers(NODE, "/r").single { it.here }.pane)
        assertTrue(desk.send(PANE, "Review of main, 1 comment:\n\n1. a:1"))
        until("the reply") { node.frames("input.text").isNotEmpty() || node.received.any { "Review of main" in it } }
        until("the submit") { node.received.any { "\\r" in it } }
        assertEquals("Review of main, 1 comment:\n\n1. a:1", app.store.pane(PANE).sends.all.single().text)
    }

    @Test
    fun aReadOnlyDeviceIsOfferedNothing() = live(role = "readonly") { desk, _, _ ->
        assertEquals(emptySet(), desk.offers(NODE))
        assertEquals(emptyList(), desk.reviewers(NODE, "/r"))
    }
}
