package dev.kampr.shared

import dev.kampr.shared.model.ForwardTarget
import dev.kampr.shared.model.forwardOf
import dev.kampr.shared.model.runsOn
import dev.kampr.shared.wire.NodeInfo
import kotlin.test.Test
import kotlin.test.assertEquals

private val LOCAL = NodeInfo(id = "01JA", name = "comingclean", kind = "local", addrs = listOf("192.168.1.6"))
private val PEER = NodeInfo(id = "01JB", name = "haymaker", kind = "peer", addrs = listOf("192.168.1.9", "fd00::9"))
private val NODES = listOf(LOCAL, PEER)

class ForwardLinksTest {
    @Test
    fun aLoopbackLinkIsThatPortOnTheMachineThatPrintedItAndAnythingElseIsNot() {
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
            "ftp://localhost:21/" to null,
            "localhost:5173" to null,
            "file:///home/u/index.html" to null,
            "/home/u/src/main.rs" to null,
        )
        for ((link, port) in table) {
            val target = forwardOf(link, PEER.id, NODES, null)
            assertEquals(port?.let { PEER.id to it }, target?.let { it.nodeId to it.port }, link)
        }
    }

    @Test
    fun aLinkKeepsItsPathQueryAndFragmentAsTheyWerePrinted() {
        val table = listOf(
            "http://localhost:5173" to "/",
            "http://localhost:5173/" to "/",
            "https://192.168.1.9:8008/somedir" to "/somedir",
            "http://localhost:5173/a%20b/%2Fc/?x=1&u=http://d/#top" to "/a%20b/%2Fc/?x=1&u=http://d/#top",
            "http://localhost:5173?q=1" to "/?q=1",
            "http://localhost:5173#/route" to "/#/route",
            "http://user@localhost:5173/@scope/x" to "/@scope/x",
            "http://localhost:5173//evil.example/" to "//evil.example/",
        )
        for ((link, path) in table) assertEquals(path, forwardOf(link, PEER.id, NODES, null)?.path, link)
    }

    @Test
    fun aLinkToAMachinesOwnAddressIsThatPortOnThatMachineWhicheverPanePrintedIt() {
        val table = listOf(
            Triple("http://192.168.1.9:5173/", LOCAL.id, ForwardTarget(PEER.id, 5173)),
            Triple("http://192.168.1.9:5173/", PEER.id, ForwardTarget(PEER.id, 5173)),
            Triple("https://[fd00::9]:8443/", LOCAL.id, ForwardTarget(PEER.id, 8443)),
            Triple("http://192.168.1.6:3000/", PEER.id, ForwardTarget(LOCAL.id, 3000)),
            Triple("http://192.168.1.7:5173/", PEER.id, null),
            Triple("http://192.168.1.9/", PEER.id, null),
        )
        for ((link, printedOn, want) in table) assertEquals(want, forwardOf(link, printedOn, NODES, null), "$link on $printedOn")
    }

    @Test
    fun aLinkToTheMachineThisClientRunsOnOpensAsItIs() {
        assertEquals(null, forwardOf("http://localhost:5173/", LOCAL.id, NODES, "127.0.0.1:8790"))
        assertEquals(null, forwardOf("http://192.168.1.6:5173/", PEER.id, NODES, "127.0.0.1:8790"))
        assertEquals(ForwardTarget(PEER.id, 5173), forwardOf("http://192.168.1.9:5173/", LOCAL.id, NODES, "127.0.0.1:8790"))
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
