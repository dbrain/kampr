package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val SECRET = "q3J9xV0bT6kZ2mWn8pLr4sYc1dEf7gHa5uIo0jKl9zX"

private fun pairedWith(base: String) = MemoryPrefs().apply {
    set("endpoint", base)
    set("token", "kmp_tok")
    set("gate", SECRET)
    set("device", "dev_1")
}

// Forgetting a token on the phone leaves it valid on the node for as long as it lives, so signing
// out tells the node too. The node being away must not keep the phone signed in.
class SignOutTest {
    @Test
    fun signingOutRevokesTheTokenOnTheNodeAndForgetsItHere() {
        val node = RecordingNode { _, path -> if (path == "/auth/logout") 204 to "" else 200 to "{}" }
        node.start()
        val scope = CoroutineScope(SupervisorJob())
        try {
            runBlocking {
                val app = AppState(scope, KamprStore(), pairedWith(node.base), null, NoPush())
                app.signOut()
                until("the logout") { node.asked.any { it.path == "/auth/logout" } }
                val logout = node.asked.first { it.path == "/auth/logout" }
                assertEquals("POST", logout.method)
                assertEquals("Bearer kmp_tok", logout.headers["authorization"])
                assertEquals(SECRET, logout.headers["x-kampr-gate"])
                assertNull(app.endpoint?.token, "the token outlived signing out")
                assertNull(app.deviceId)
                assertEquals(node.base, app.endpoint?.baseUrl, "the address is worth keeping for pairing again")
            }
        } finally {
            scope.cancel()
            node.stop()
        }
    }

    @Test
    fun aNodeThatCannotBeReachedDoesNotKeepThisDeviceSignedIn() {
        val scope = CoroutineScope(SupervisorJob())
        try {
            val app = AppState(scope, KamprStore(), pairedWith("http://127.0.0.1:${portWithNothingOnIt()}"), null, NoPush())
            app.signOut()
            assertNull(app.endpoint?.token)
            assertNull(app.deviceId)
        } finally {
            scope.cancel()
        }
    }
}
