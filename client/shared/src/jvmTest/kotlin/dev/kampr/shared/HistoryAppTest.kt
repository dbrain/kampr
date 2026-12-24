package dev.kampr.shared

import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.model.SearchKind
import dev.kampr.shared.model.groups
import dev.kampr.shared.model.parseTerm
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.push.NoPush
import dev.kampr.shared.ui.AppState
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.PaneView
import dev.kampr.shared.ui.Screen
import dev.kampr.shared.ui.SearchRow
import dev.kampr.shared.wire.SearchHit
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

private const val HUB = "01JHUB"
private const val PEER = "01JPEER"

private fun hello() = """{"t":"hello","protocol":1,"node_id":"$HUB","node_name":"hub","build":"test",""" +
    """"role":"full","caps":{"manage":true},"security":{"tier":0,"passkeys":false}}"""

private fun sent(node: StubNode, op: String): List<JsonObject> = node.received
    .mapNotNull { runCatching { Wire.json.parseToJsonElement(it) as JsonObject }.getOrNull() }
    .filter { (it["t"] as? JsonPrimitive)?.content == "manage" && (it["op"] as? JsonPrimitive)?.content == op }

private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.content

private const val OFFERS = """"ops":["history.list","history.search","pane.tags"]"""

// The hub offers all three; the peer is a node too old to say it has any.
private fun herd(vararg panes: String, peerOps: String = """"ops":[]""") = """{"t":"herd","nodes":[{"id":"$HUB","name":"hub","kind":"local",$OFFERS},{"id":"$PEER","name":"peer",$peerOps}],""" +
    """"panes":[${panes.joinToString(",")}]}"""

private fun native(id: String) = """{"id":"$HUB/n:$id","node_id":"$HUB","provider":"native","agent_status":"unknown"}"""

private fun entry(id: String, ended: Long, command: String = "bash") = """{"id":"$HUB/n:$id","node_id":"$HUB","session":"$id","kind":"native","command":"$command","ended_unix":$ended,"exit":{"code":0}}"""

// Over a real socket: what each of these gets wrong is a frame that never leaves, leaves twice, or
// leaves for the wrong machine.
class HistoryAppTest {
    private fun live(prefs: Prefs = MemoryPrefs(), compact: Boolean = false, body: suspend (AppState, StubNode) -> Unit) {
        val node = StubNode(hello()).apply { start() }
        val scope = CoroutineScope(SupervisorJob())
        val app = AppState(scope, KamprStore(), prefs, null, NoPush()).apply {
            this.compact = compact
            go(Screen.Herd)
        }
        try {
            runBlocking {
                app.connection.connect(Endpoint("http://127.0.0.1:${node.port}"))
                until("the session") { app.store.status.value is ConnectionStatus.Live }
                body(app, node)
            }
        } finally {
            app.connection.disconnect()
            scope.cancel()
            node.stop()
        }
    }

    private suspend fun answerHistory(node: StubNode, vararg entries: String) {
        until("the ask") { sent(node, "history.list").isNotEmpty() }
        val ask = sent(node, "history.list").last()
        node.push("""{"t":"managed","op":"history.list","ok":true,"rid":"${ask.text("rid")}","history":[${entries.joinToString(",")}]}""")
    }

    @Test
    fun isEndedAsksEachShownMachineThatOffersItAndListsTheArchiveNewestFirst() = live { app, node ->
        node.push(herd())
        until("the herd") { app.store.herd.value.known }
        delay(150)
        assertEquals(emptyList(), sent(node, "history.list"), "nothing asks for the archive before is:ended")

        app.filtering.focus(listOf(parseTerm("is:ended")!!))
        answerHistory(node, entry("B", 1_765_260_100), entry("A", 1_765_260_000), entry("C", 1_765_260_200))
        until("the archive") { app.filtering.listed(app.store.herd.value).groups().any { it.panes.size == 3 } }
        delay(150)
        assertEquals(listOf(HUB), sent(node, "history.list").map { it.text("node") })
        val listed = app.filtering.listed(app.store.herd.value).groups().single { it.node.id == HUB }
        assertEquals(listOf("$HUB/n:C", "$HUB/n:B", "$HUB/n:A"), listed.terminals.map { it.id })
    }

    @Test
    fun aMachineIsAskedAgainOnceOneOfItsSessionsHasEnded() = live { app, node ->
        node.push(herd(native("X")))
        until("the herd") { app.store.herd.value.panes.isNotEmpty() }
        app.filtering.focus(listOf(parseTerm("is:ended")!!))
        until("the ask") { sent(node, "history.list").size == 1 }
        node.push(herd(native("X"), native("Y")))
        delay(200)
        assertEquals(1, sent(node, "history.list").size, "a session starting put nothing in the archive")
        node.push(herd(native("Y")))
        until("the second ask") { sent(node, "history.list").size == 2 }
    }

    @Test
    fun aFocusOnAnotherMachineAsksNothingOfThisOne() = live { app, node ->
        node.push(herd(peerOps = OFFERS))
        until("the herd") { app.store.herd.value.known }
        app.filtering.focus(listOf(parseTerm("@peer")!!))
        app.filtering.focus(listOf(parseTerm("is:ended")!!))
        until("the ask") { sent(node, "history.list").isNotEmpty() }
        delay(150)
        assertEquals(listOf(PEER), sent(node, "history.list").map { it.text("node") })
    }

    // The node serves watch on an id that left the herd; the client must neither eject the operator
    // from it nor take it for a closed pane.
    @Test
    fun anArchivedSessionOpensAndStaysOpen() = live(compact = true) { app, node ->
        node.push(herd())
        until("the herd") { app.store.herd.value.known }
        app.filtering.focus(listOf(parseTerm("is:ended")!!))
        answerHistory(node, entry("A", 1_765_260_000, "cargo test"))
        until("the archive") { app.store.paneInfo("$HUB/n:A") != null }
        app.openPane("$HUB/n:A")
        assertEquals("$HUB/n:A", (app.screen as Screen.Pane).paneId)
        assertTrue("$HUB/n:A" in app.connection.observedPanes())
        until("the watch") { node.received.any { it.contains(""""t":"watch"""") && it.contains("$HUB/n:A") } }
        assertNotNull(app.store.paneInfo("$HUB/n:A")?.exited)
        node.push(herd(native("Z")))
        node.push(herd())
        delay(200)
        assertEquals("$HUB/n:A", (app.screen as Screen.Pane).paneId)
    }

    @Test
    fun outputSearchAsksOncePausedAndOnlyWhatOffersIt() = live { app, node ->
        node.push(herd(peerOps = """"ops":["history.list"]"""))
        until("the herd") { app.store.herd.value.known }
        app.filtering.useSearch(app.filtering.search.copy(pauseMs = 80))
        for (typed in listOf("c", "ca", "car", "carg", "cargo")) app.filtering.typed(typed)
        until("the search") { sent(node, "history.search").isNotEmpty() }
        delay(250)
        val asks = sent(node, "history.search")
        assertEquals(listOf("cargo"), asks.map { it.text("query") })
        assertEquals(listOf(HUB), asks.map { it.text("node") })
    }

    @Test
    fun whatIsTooShortATermOrTurnedOffIsNotSearched() = live { app, node ->
        node.push(herd())
        until("the herd") { app.store.herd.value.known }
        app.filtering.useSearch(app.filtering.search.copy(pauseMs = 20))
        app.filtering.typed("ca")
        delay(150)
        app.filtering.typed("@hub")
        delay(150)
        app.filtering.typed(">rename")
        delay(150)
        app.filtering.useSearch(app.filtering.search.copy(output = false))
        app.filtering.typed("cargo")
        delay(150)
        assertEquals(emptyList(), sent(node, "history.search"))
    }

    @Test
    fun anAnswerToAReplacedQueryIsDroppedAndAnEarlyStopIsSaid() = live { app, node ->
        node.push(herd())
        until("the herd") { app.store.herd.value.known }
        app.filtering.useSearch(app.filtering.search.copy(pauseMs = 20))
        app.filtering.typed("first")
        until("the first") { sent(node, "history.search").size == 1 }
        val first = sent(node, "history.search").single().text("rid")
        app.filtering.typed("second")
        until("the second") { sent(node, "history.search").size == 2 }
        val second = sent(node, "history.search").last().text("rid")
        node.push("""{"t":"managed","op":"history.search","ok":true,"rid":"$first","hits":[{"pane":"$HUB/n:A","line":"first","ended":true}]}""")
        node.push(
            """{"t":"managed","op":"history.search","ok":true,"rid":"$second","stopped":"timeout",""" +
                """"hits":[{"pane":"$HUB/n:B","line":"the second line","ended":false,"title":"build"}]}""",
        )
        until("the answer") { app.filtering.rows.isNotEmpty() }
        delay(150)
        assertEquals(listOf("the second line"), app.filtering.rows.map { it.hit.line })
        assertEquals(listOf("build"), app.filtering.rows.map { it.title })
        assertEquals("second", app.filtering.asked)
        assertEquals(listOf("hub stopped early: it ran out of time"), app.filtering.notes)
    }

    @Test
    fun aHitOpensItsSessionWithTheFindAlreadyOnIt() = live { app, node ->
        node.push(herd())
        until("the herd") { app.store.herd.value.known }
        app.openHit(SearchRow(SearchKind.Output, HUB, SearchHit("$HUB/n:GONE", "error: it broke", ended = true), "hub", "build"), "broke")
        assertEquals("$HUB/n:GONE", (app.screen as Screen.Pane).paneId)
        assertEquals("$HUB/n:GONE", app.findingOn)
        assertEquals("broke", app.findQuery)
        until("the find") { node.received.any { it.contains(""""t":"find"""") && it.contains("broke") } }
        until("the record") { sent(node, "history.list").isNotEmpty() }
        val ask = sent(node, "history.list").single()
        assertEquals(listOf("$HUB/n:GONE"), (ask["ids"] as JsonArray).map { (it as JsonPrimitive).content })
        node.push("""{"t":"managed","op":"history.list","ok":true,"rid":"${ask.text("rid")}","history":[${entry("GONE", 1_765_260_000)}]}""")
        until("the name") { app.store.paneInfo("$HUB/n:GONE") != null }
    }

    private val everything = """"ops":["search.convos","search.files","history.search"]"""

    private fun places(node: StubNode) = listOf("search.convos", "search.files", "history.search").associateWith { op -> sent(node, op).map { it.text("node") } }

    @Test
    fun everywhereIsAskedOnlyWhenTurnedOnAndOnlyForThatSearch() = live { app, node ->
        node.push(herd(peerOps = everything))
        until("the herd") { app.store.herd.value.known }
        app.filtering.useSearch(app.filtering.search.copy(pauseMs = 20))
        assertTrue(app.filtering.reaches)
        app.filtering.typed("relay")
        until("output") { sent(node, "history.search").size == 2 }
        delay(100)
        assertEquals(emptyList(), sent(node, "search.convos") + sent(node, "search.files"))

        app.filtering.reach(true)
        until("everywhere") { sent(node, "search.files").isNotEmpty() && sent(node, "history.search").size == 4 }
        assertEquals(mapOf("search.convos" to listOf(PEER), "search.files" to listOf(PEER), "history.search" to listOf(HUB, PEER, HUB, PEER)), places(node))
        val asks = listOf("search.convos", "search.files", "history.search").map { sent(node, it).last().text("ask") }
        assertEquals(1, asks.toSet().size, "one box: $asks")

        app.filtering.closed()
        assertEquals(false, app.filtering.everywhere)
        app.filtering.useSearch(app.filtering.search.copy(everywhere = true))
        assertEquals(true, app.filtering.everywhere)
    }

    @Test
    fun whatIsFoundIsListedAKindAtATimeAndAMachineStillReadingIsAskedAgain() = live { app, node ->
        node.push(herd(peerOps = everything))
        until("the herd") { app.store.herd.value.known }
        app.filtering.useSearch(app.filtering.search.copy(pauseMs = 20, output = false, everywhere = true))
        app.filtering.typed("relay")
        until("the asks") { sent(node, "search.files").isNotEmpty() && sent(node, "search.convos").isNotEmpty() }
        val (files, convos) = listOf("search.files", "search.convos").map { sent(node, it).last().text("rid") }
        node.push("""{"t":"managed","op":"search.files","ok":true,"rid":"$files","total":9,"hits":[{"path":"/u/relay.rs","row":3,"line":"fn relay()","title":"relay.rs"}]}""")
        node.push("""{"t":"managed","op":"search.convos","ok":true,"rid":"$convos","total":1,"stopped":"unread","unread":5,"hits":[{"pane":"$PEER/past:x","turn":"t1","agent":"claude","line":"the relay","title":"slow relay","ended":true}]}""")
        until("both") { app.filtering.rows.size == 2 }
        assertEquals(listOf(SearchKind.Convos, SearchKind.Files), app.filtering.rows.map { it.kind })
        assertEquals(9, app.filtering.counted(SearchKind.Files))
        assertEquals(listOf("peer is still reading 5 conversations"), app.filtering.notes)
        until("the second ask") { sent(node, "search.convos").size == 2 }
        val again = sent(node, "search.convos").last().text("rid")
        node.push("""{"t":"managed","op":"search.convos","ok":true,"rid":"$again","total":0,"hits":[]}""")
        until("its answer") { app.filtering.rows.size == 1 }
        assertEquals(emptyList(), app.filtering.notes)
    }

    @Test
    fun aPastConversationOpensOnItsTurnAndAFileOnItsLine() = live { app, node ->
        node.push(herd(peerOps = everything))
        until("the herd") { app.store.herd.value.known }
        val said = SearchHit("$PEER/past:x", "the relay", ended = true, title = "slow relay", turn = "t1", role = "user", agent = "claude")
        app.openHit(SearchRow(SearchKind.Convos, PEER, said, "peer", "slow relay"), "relay")
        assertEquals("$PEER/past:x" to PaneView.Conversation, (app.screen as Screen.Pane).let { it.paneId to it.view })
        assertEquals("t1", app.store.pane("$PEER/past:x").landing?.turn)
        assertEquals("slow relay", app.store.paneInfo("$PEER/past:x")?.title)
        until("the watch") { node.received.any { it.contains(""""t":"watch"""") && it.contains("$PEER/past:x") } }

        app.openHit(SearchRow(SearchKind.Files, PEER, SearchHit("", "fn relay()", path = "/u/relay.rs", row = 3), "peer", "relay.rs"), "relay")
        assertEquals("/u/relay.rs" to 3, (app.files.single() as FilesPlace.File).let { it.path to it.line })
    }

    @Test
    fun theFiltersOutliveTheAppThatSetThem() {
        val prefs = MemoryPrefs()
        live(prefs) { app, _ ->
            app.filtering.stand(listOf(parseTerm("-is:agent")!!))
            app.filtering.focus(listOf(parseTerm("@hub")!!))
        }
        live(prefs) { app, _ ->
            assertEquals(listOf("-is:agent"), app.filtering.filters.standing.map { it.text })
            assertEquals(listOf("@hub"), app.filtering.filters.focus.map { it.text })
            app.filtering.clearFocus()
            assertEquals(listOf("-is:agent"), app.filtering.filters.active.terms.map { it.text })
        }
    }
}
