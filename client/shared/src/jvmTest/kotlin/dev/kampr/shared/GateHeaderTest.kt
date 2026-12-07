package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.net.AttachmentApi
import dev.kampr.shared.net.AuthApi
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.KamprConnection
import dev.kampr.shared.net.NoPasskeys
import dev.kampr.shared.net.NodeApi
import dev.kampr.shared.net.PasskeyApi
import dev.kampr.shared.net.PushApi
import dev.kampr.shared.net.createHttpClient
import dev.kampr.shared.net.endpointFrom
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val SECRET = "q3J9xV0bT6kZ2mWn8pLr4sYc1dEf7gHa5uIo0jKl9zX"
private const val GATE = "x-kampr-gate"

private val PAIRED = """{"token":"kmp_new","device":{"id":"dev_1","name":"phone","role":"full"}}"""

private fun everyRoute(node: RecordingNode, endpoint: Endpoint) = runBlocking {
    val client = createHttpClient()
    try {
        NodeApi(client, endpoint).info()
        NodeApi(client, endpoint).warm()
        AuthApi(client, endpoint).pair("2KQK-RB5Y")
        AuthApi(client, endpoint).devices()
        AuthApi(client, endpoint).revoke("dev_2")
        PushApi(client, endpoint).state()
        AttachmentApi(client, endpoint).fetch("n/1", "att")
        PasskeyApi(client, endpoint, NoPasskeys()).signIn()
    } finally {
        client.close()
    }
    node.asked.toList()
}

// Behind Caddy's gate a request without the secret is a 404 from the proxy, never a Kampr answer,
// so one route that forgets it is a feature that silently does not exist on a gated node.
class GateHeaderTest {
    @Test
    fun everyRequestToAGatedEndpointCarriesTheGate() {
        val node = RecordingNode { _, _ -> 200 to "{}" }
        node.start()
        try {
            val asked = everyRoute(node, Endpoint(node.base, "kmp_tok", SECRET))
            assertTrue(asked.size >= 8, "fewer requests than routes: ${asked.map { it.path }}")
            for (request in asked) {
                assertEquals(SECRET, request.headers[GATE], "${request.method} ${request.path} went without the gate")
            }
        } finally {
            node.stop()
        }
    }

    @Test
    fun anUngatedEndpointSendsNoGate() {
        val node = RecordingNode { _, _ -> 200 to "{}" }
        node.start()
        try {
            for (request in everyRoute(node, Endpoint(node.base, "kmp_tok"))) {
                assertTrue(GATE !in request.headers, "${request.path} carried a gate nobody gave it")
            }
        } finally {
            node.stop()
        }
    }

    // A browser cannot put a header on a WebSocket, which is why it has a cookie; this client can,
    // and the upgrade is the one request a live session makes.
    @Test
    fun theSocketUpgradeCarriesTheGate() {
        val node = StubNode()
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        try {
            runBlocking {
                KamprConnection(scope, KamprStore()).connect(Endpoint("http://127.0.0.1:${node.port}", "kmp_tok", SECRET))
                until("the upgrade") { node.accepted.get() > 0 }
                val upgrade = node.upgrades.first()
                assertTrue(
                    upgrade.any { it.equals("$GATE: $SECRET", ignoreCase = true) },
                    "the upgrade went without the gate: $upgrade",
                )
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }

    // The unlock link is read once; every launch after that has only what was kept.
    @Test
    fun theGateFromAnUnlockLinkIsKeptWithTheEnrolment() {
        val node = RecordingNode { _, path -> if (path == "/auth/pair") 200 to PAIRED else 200 to "{}" }
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        val prefs = MemoryPrefs()
        try {
            runBlocking {
                val app = AppState(scope, KamprStore(), prefs, null, NoPush())
                app.useEndpoint(requireNotNull(endpointFrom("${node.base}/_gate/$SECRET", "2KQK-RB5Y")))
                until("the enrolment") { app.endpoint?.token == "kmp_new" }
                val pair = node.asked.first { it.path == "/auth/pair" }
                assertEquals(SECRET, pair.headers[GATE], "pairing went without the gate")

                val relaunched = AppState(scope, KamprStore(), prefs, null, NoPush())
                assertEquals(Endpoint(node.base, "kmp_new", SECRET), relaunched.endpoint)

                relaunched.useEndpoint(Endpoint(node.base))
                until("the address alone to be adopted") { node.asked.count { it.path == "/api/node" } >= 2 }
                assertEquals(SECRET, relaunched.endpoint?.gate, "typing the address alone threw the gate away")
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }
}
