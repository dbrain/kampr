package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.DeepLink
import dev.kampr.shared.ui.deepLinkOf
import dev.kampr.shared.ui.withoutApproval
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals

private const val NOW_S = 1_800_000_000L

internal fun approvalsFrame(vararg items: String) = """{"t":"approvals","items":[${items.joinToString(",")}]}"""

internal fun approvalJson(id: String, state: String = "pending", expiresAt: Long = NOW_S + 300, at: Long = NOW_S) = """{"id":"$id","grant":"Claude on dev","action":"start","node":"01JHUB","cwd":"~/dev",""" +
    """"summary":"cargo test","state":"$state","at":$at,"expires_at":$expiresAt}"""

private fun withApp(role: String = "full", body: (AppState, KamprStore) -> Unit) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
    try {
        val store = KamprStore()
        store.accept(Wire.decode("""{"t":"hello","protocol":1,"node_id":"01JHUB","node_name":"hub","build":"t","role":"$role"}""")!!)
        body(AppState(scope, store, MemoryPrefs(), null, NoPush()), store)
    } finally {
        scope.cancel()
    }
}

class ApprovalsTest {
    @Test
    fun anApprovalsFrameDecodesEveryField() {
        val frame = Wire.decode(approvalsFrame(approvalJson("01A"), """{"id":"01B","grant":"g","action":"input","node":"n","pane":"n/w1:p1","summary":"y","state":"allowed","at":1,"expires_at":2}"""))
        assertEquals(
            ServerMsg.Approvals(
                listOf(
                    Approval("01A", "Claude on dev", "start", "01JHUB", "~/dev", null, "cargo test", "pending", NOW_S, NOW_S + 300),
                    Approval("01B", "g", "input", "n", null, "n/w1:p1", "y", "allowed", 1, 2),
                ),
            ),
            frame,
        )
    }

    @Test
    fun anApprovalSaysWhichOfAGrantsAgentsAsked() {
        val frame = Wire.decode(approvalsFrame(approvalJson("01A").replace("\"grant\":\"Claude on dev\"", "\"grant\":\"Claude on dev\",\"session\":\"~/dev/kampr\""))) as ServerMsg.Approvals
        assertEquals("Claude on dev · ~/dev/kampr", frame.items.single().asker)
        assertEquals("Claude on dev", Wire.decode(approvalsFrame(approvalJson("01A"))).let { it as ServerMsg.Approvals }.items.single().asker)
    }

    @Test
    fun anAnswerIsTheFrameTheNodeReads() {
        for (decision in Decision.entries) {
            assertEquals(
                """{"t":"approve","id":"01A","decision":"${decision.wire}"}""",
                Wire.encode(ClientMsg.Approve("01A", decision)),
            )
        }
    }

    @Test
    fun anInstallAckSaysWhetherItWasAlreadyThere() {
        val ack = Wire.decode("""{"t":"managed","op":"mcp.install","ok":true,"installed":false}""") as ServerMsg.Managed
        assertEquals(false, ack.installed)
    }

    // What the herd's needs-you list holds: pending and unexpired, newest first. A lapse is
    // announced by nothing, so the client has to read it off the clock.
    @Test
    fun onlyPendingUnexpiredAsksAreWaiting() = withApp { app, store ->
        store.accept(
            Wire.decode(
                approvalsFrame(
                    approvalJson("old", at = NOW_S - 10),
                    approvalJson("new", at = NOW_S),
                    approvalJson("lapsed", expiresAt = NOW_S - 1),
                    approvalJson("marked", state = "lapsed"),
                    approvalJson("allowed", state = "allowed"),
                    approvalJson("denied", state = "denied"),
                ),
            )!!,
        )
        assertEquals(listOf("new", "old"), app.approvalsWaiting(NOW_S * 1000.0).map { it.id })
    }

    @Test
    fun aNewFrameReplacesTheListSoAnAnsweredAskLeavesIt() = withApp { app, store ->
        store.accept(Wire.decode(approvalsFrame(approvalJson("01A")))!!)
        store.accept(Wire.decode(approvalsFrame(approvalJson("01A", state = "allowed")))!!)
        assertEquals(emptyList(), app.approvalsWaiting(NOW_S * 1000.0))
    }

    @Test
    fun aReadOnlyDeviceIsShownNoneToAnswer() = withApp(role = "readonly") { app, store ->
        store.accept(Wire.decode(approvalsFrame(approvalJson("01A")))!!)
        assertEquals(emptyList(), app.approvalsWaiting(NOW_S * 1000.0))
    }

    @Test
    fun aNotificationsLinkCarriesTheApprovalAndItsDecision() {
        val cases = mapOf(
            "approval=01A&decision=allow" to DeepLink(approval = "01A", decision = "allow"),
            "approval=01A&decision=deny" to DeepLink(approval = "01A", decision = "deny"),
            "approval=01A" to DeepLink(approval = "01A"),
            "screen=agents" to DeepLink(screen = "agents"),
            "pane=n%2Fw1&view=conversation" to DeepLink(view = "conversation", pane = "n/w1"),
        )
        for ((search, link) in cases) {
            assertEquals(link, deepLinkOf("?$search", ""), search)
        }
        assertEquals(DeepLink(pair = "123456"), deepLinkOf("", "#pair=123456"))
    }

    // Left in the address bar, a reload would answer the same ask again.
    @Test
    fun theAnswerIsTakenOutOfTheAddressAndNothingElseIs() {
        assertEquals("", withoutApproval("?approval=01A&decision=allow"))
        assertEquals("?theme=soft", withoutApproval("?approval=01A&theme=soft"))
        assertEquals("?mode=dark", withoutApproval("?mode=dark"))
    }
}
