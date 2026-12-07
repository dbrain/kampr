package dev.kampr.shared

import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.endpointFrom
import dev.kampr.shared.net.pairingFrom
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

private const val SECRET = "q3J9xV0bT6kZ2mWn8pLr4sYc1dEf7gHa5uIo0jKl9zX"

// `kampr gate` prints `https://<host>/_gate/<secret>`: a browser opens it once for a cookie, and
// the app takes the same text as an address, keeping the origin and holding the secret apart.
class GateLinkTest {
    @Test
    fun anUnlockLinkIsTheOriginAndItsGate() {
        val cases = listOf(
            "https://kampr.example.com/_gate/$SECRET" to Endpoint("https://kampr.example.com", gate = SECRET),
            "https://kampr.example.com/_gate/$SECRET/" to Endpoint("https://kampr.example.com", gate = SECRET),
            "  https://kampr.example.com:8443/_gate/$SECRET  " to Endpoint("https://kampr.example.com:8443", gate = SECRET),
            "kampr.example.com/_gate/$SECRET" to Endpoint("https://kampr.example.com", gate = SECRET),
            "http://192.168.1.6:8790/_gate/$SECRET" to Endpoint("http://192.168.1.6:8790", gate = SECRET),
            "https://kampr.example.com" to Endpoint("https://kampr.example.com"),
        )
        for ((typed, expected) in cases) {
            assertEquals(expected, endpointFrom(typed), "typed: $typed")
            assertEquals(expected, pairingFrom(typed), "scanned: $typed")
        }
    }

    @Test
    fun aPairingCodeRidesBesideTheGate() {
        assertEquals(
            Endpoint("https://kampr.example.com", "2KQK-RB5Y", SECRET),
            endpointFrom("https://kampr.example.com/_gate/$SECRET", "2KQK-RB5Y"),
        )
        assertEquals(
            Endpoint("https://kampr.example.com", "2KQK-RB5Y", SECRET),
            pairingFrom("https://kampr.example.com/_gate/$SECRET#pair=2KQK-RB5Y"),
        )
    }

    @Test
    fun aGateThatIsNotOneIsNoAddress() {
        for (bad in listOf(
            "https://kampr.example.com/_gate/",
            "https://kampr.example.com/_gate",
            "https://kampr.example.com/_gate/short",
            "https://kampr.example.com/_gate/$SECRET/more",
            "https://kampr.example.com/_gate/$SECRET%0d%0aX-Evil:1",
            "https://kampr.example.com/_gate/" + "x".repeat(300),
        )) {
            assertNull(endpointFrom(bad), "typed: $bad")
            assertNull(pairingFrom(bad), "scanned: $bad")
        }
    }
}
