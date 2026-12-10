package dev.kampr.shared

import dev.kampr.shared.model.forwardedPort
import dev.kampr.shared.model.runsOn
import dev.kampr.shared.wire.NodeInfo
import kotlin.test.Test
import kotlin.test.assertEquals

private val LOCAL = NodeInfo(id = "01JA", name = "comingclean", kind = "local")
private val PEER = NodeInfo(id = "01JB", name = "haymaker", kind = "peer")

class ForwardLinksTest {
    @Test
    fun aLoopbackLinkWithAPortIsThatPortAndAnythingElseIsNot() {
        val table = listOf(
            "http://localhost:5173/" to 5173,
            "http://localhost:5173" to 5173,
            "https://LOCALHOST:8443/app?x=1#top" to 8443,
            "http://127.0.0.1:3000/api" to 3000,
            "http://[::1]:8080/" to 8080,
            "http://0.0.0.0:4321?q" to 4321,
            "http://localhost:5173#frag" to 5173,
            "http://user@localhost:9000/" to 9000,
            "http://localhost/" to null,
            "http://localhost:/" to null,
            "http://localhost:0/" to null,
            "http://localhost:70000/" to null,
            "http://localhost:51x3/" to null,
            "http://127.0.0.2:3000/" to null,
            "http://localhost.example.com:5173/" to null,
            "https://example.com:5173/" to null,
            "http://192.168.1.6:5173/" to null,
            "ftp://localhost:21/" to null,
            "localhost:5173" to null,
            "file:///home/u/index.html" to null,
            "/home/u/src/main.rs" to null,
        )
        for ((link, port) in table) assertEquals(port, forwardedPort(link, onThatMachine = false), link)
    }

    @Test
    fun aLinkPrintedOnTheMachineThisClientRunsOnOpensAsItIs() {
        assertEquals(null, forwardedPort("http://localhost:5173/", onThatMachine = true))
    }

    @Test
    fun theClientIsOnAMachineOnlyWhenItReachesItsNodeOverLoopbackAndThatNodeIsTheLocalOne() {
        val table = listOf(
            Triple("127.0.0.1:8790", LOCAL, true),
            Triple("localhost:8790", LOCAL, true),
            Triple("localhost", LOCAL, true),
            Triple("[::1]:8790", LOCAL, true),
            Triple("127.0.0.1:8790", PEER, false),
            Triple("kampr.oldug.com", LOCAL, false),
            Triple("192.168.1.6:8790", LOCAL, false),
            Triple(null, LOCAL, false),
        )
        for ((host, node, here) in table) assertEquals(here, runsOn(host, node), "$host ${node.kind}")
        assertEquals(false, runsOn("127.0.0.1:8790", null))
    }
}
