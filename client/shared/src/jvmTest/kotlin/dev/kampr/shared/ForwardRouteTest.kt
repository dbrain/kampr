package dev.kampr.shared

import dev.kampr.shared.model.ForwardTarget
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.ForwardApi
import dev.kampr.shared.net.Forwarded
import dev.kampr.shared.net.createHttpClient
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val MINTED = "https://5173-haymaker.kampr.oldug.com/_gate/s3cr3t/_kampr/open?t=tkt"

class ForwardRouteTest {
    private fun <T> withNode(status: Int, body: String, block: (RecordingNode, ForwardApi) -> T): T {
        val node = RecordingNode { _, _ -> status to body }
        node.start()
        val client = createHttpClient()
        return try {
            block(node, ForwardApi(client, Endpoint(node.base, "kmp_live", "gate_s3cr3t_0123456789")))
        } finally {
            client.close()
            node.stop()
        }
    }

    @Test
    fun aForwardIsAskedOfTheConnectedNodeWithTheDeviceTokenAndAnswersWithTheUrlItMinted() = withNode(200, """{"url":"$MINTED"}""") { node, api ->
        val got = runBlocking { api.open(ForwardTarget("01JB", 5173, "/a%20b?x=1&y=%2F#top")) }
        assertEquals(Forwarded.Opened(MINTED), got)
        val asked = node.asked.single()
        assertEquals("POST", asked.method)
        assertEquals("/api/forward", asked.path)
        assertEquals("Bearer kmp_live", asked.headers["authorization"])
        assertEquals("gate_s3cr3t_0123456789", asked.headers["x-kampr-gate"])
        assertContains(asked.headers["content-type"].orEmpty(), "application/json")
        val sent = Json.parseToJsonElement(asked.body).jsonObject
        assertEquals("01JB", sent["node"]?.jsonPrimitive?.content)
        assertEquals(5173, sent["port"]?.jsonPrimitive?.int)
        assertEquals("/a%20b?x=1&y=%2F#top", sent["path"]?.jsonPrimitive?.content)
    }

    @Test
    fun eachRefusalSaysWhyInWordsAndNeverOpensAnything() {
        val table = listOf(
            403 to "read-only",
            404 to "does not know that machine",
            409 to "not set up",
            502 to "502",
            200 to "no address",
        )
        for ((status, words) in table) {
            withNode(status, if (status == 200) "{}" else "") { _, api ->
                val got = runBlocking { api.open(ForwardTarget("01JB", 5173)) }
                assertTrue(got is Forwarded.Refused, "$status opened $got")
                assertContains(got.reason, words, message = "$status")
            }
        }
    }

    @Test
    fun aNodeThatIsNotThereIsAReasonRatherThanAnException() {
        val client = createHttpClient()
        val got = try {
            runBlocking { ForwardApi(client, Endpoint("http://127.0.0.1:${portWithNothingOnIt()}", "kmp_live")).open(ForwardTarget("01JB", 5173)) }
        } finally {
            client.close()
        }
        assertTrue(got is Forwarded.Refused)
        assertContains(got.reason, "Could not reach the node")
    }
}
