package dev.kampr.shared.wire

import dev.kampr.shared.model.Rest
import dev.kampr.shared.push.Notice
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

object Wire {
    val json: Json = Json {
        ignoreUnknownKeys = true
        isLenient = true
        explicitNulls = false
        encodeDefaults = false
        coerceInputValues = true
    }

    fun decode(text: String): ServerMsg? = runCatching { decodeElement(json.parseToJsonElement(text)) }.getOrNull()

    fun decodeElement(element: JsonElement): ServerMsg? {
        val obj = element as? JsonObject ?: return null
        return when (obj.str("t")) {
            "hello" -> ServerMsg.Hello(
                protocol = obj.int("protocol") ?: 1,
                nodeId = obj.str("node_id").orEmpty(),
                nodeName = obj.str("node_name").orEmpty(),
                build = obj.str("build").orEmpty(),
                role = obj.str("role") ?: "full",
                caps = obj.decode("caps") ?: Caps(),
                security = obj.decode("security") ?: Security(),
            )

            "role" -> ServerMsg.RoleChanged(role = obj.str("role") ?: return null)

            "herd" -> ServerMsg.Herd(
                nodes = obj.decodeList<NodeInfo>("nodes"),
                panes = obj.decodeList<PaneInfo>("panes"),
            )

            "herd.patch" -> ServerMsg.HerdPatch(
                added = obj.decode<HerdDelta>("added") ?: HerdDelta(),
                changed = obj.decode<HerdDelta>("changed") ?: HerdDelta(),
                removedIds = obj.strings("removed_ids"),
            )

            "styles" -> ServerMsg.Styles(
                from = obj.int("from") ?: 0,
                styles = obj.decodeList<Style>("styles"),
            )

            "grid.reset" -> ServerMsg.GridReset(
                pane = obj.str("pane") ?: return null,
                cols = obj.int("cols") ?: return null,
                rows = obj.int("rows") ?: return null,
                rowsData = obj.decodeList<RowDiff>("rows_data"),
                cursor = obj.decode<Cursor>("cursor") ?: Cursor(),
                links = obj.strings("links"),
                reflow = obj.str("reflow"),
            )

            "grid.patch" -> ServerMsg.GridPatch(
                pane = obj.str("pane") ?: return null,
                rows = obj.decodeList<RowDiff>("rows"),
                cursor = obj.decode<Cursor>("cursor"),
                links = obj.strings("links"),
            )

            "find" -> ServerMsg.Found(
                pane = obj.str("pane") ?: return null,
                query = obj.str("query") ?: "",
                matches = obj.decodeList<FindMatch>("matches"),
                total = obj.int("total") ?: 0,
                current = obj.int("current"),
            )

            "convo.find" -> ServerMsg.ConvoFound(
                pane = obj.str("pane") ?: return null,
                query = obj.str("query") ?: "",
                matches = obj.decodeList<ConvoMatch>("matches"),
                total = obj.int("total") ?: 0,
            )

            "pasted" -> ServerMsg.Pasted(
                pane = obj.str("pane") ?: return null,
                id = obj.str("id"),
                path = obj.str("path"),
                text = obj.str("text"),
                refused = obj.str("refused"),
            )

            "clipboard" -> ServerMsg.Copied(
                pane = obj.str("pane") ?: return null,
                text = obj.str("text"),
                bytes = obj.long("bytes") ?: 0,
            )

            "scrollback" -> ServerMsg.Scrollback(
                pane = obj.str("pane") ?: return null,
                fromTop = obj.int("from_top") ?: 0,
                rows = obj.decodeList<RowDiff>("rows"),
                totalRows = obj.int("total_rows") ?: 0,
                complete = obj.bool("complete") ?: false,
                capped = obj.bool("capped") ?: false,
                era = obj.int("era") ?: 0,
            )

            "convo" -> ServerMsg.Convo(
                pane = obj.str("pane") ?: return null,
                cursor = obj.str("cursor"),
                more = obj.bool("more") ?: false,
                turns = obj.decodeList<Turn>("turns").map(Turn::marked),
                fresh = obj.bool("fresh") ?: false,
                sub = obj.str("sub"),
            )

            "convo.turn" -> ServerMsg.ConvoTurn(
                pane = obj.str("pane") ?: return null,
                turns = obj.decodeList<Turn>("turns").ifEmpty { listOfNotNull(obj.decode<Turn>("turn")) }.map(Turn::marked),
                sub = obj.str("sub"),
            )

            "convo.composer" -> ServerMsg.ConvoComposer(
                pane = obj.str("pane") ?: return null,
                text = obj.str("text"),
                clear = obj.str("clear"),
                caret = obj.int("caret"),
                keys = obj.decode<EditKeys>("keys"),
            )

            "convo.facets" -> ServerMsg.ConvoFacets(
                pane = obj.str("pane") ?: return null,
                facets = obj.decode<Facets>("facets") ?: Facets(),
            )

            "pending" -> ServerMsg.Pending(
                pane = obj.str("pane") ?: return null,
                question = obj.str("question")?.takeIf { it.isNotBlank() },
                options = obj.decodeList<PendingOption>("options"),
                source = obj.str("source") ?: "screen",
                header = obj.str("header")?.takeIf { it.isNotBlank() },
                multi = obj.bool("multi") ?: false,
                context = obj.str("context")?.takeIf { it.isNotBlank() },
                id = obj.str("id"),
                kind = obj.str("kind"),
                fields = obj.decodeList<PendingField>("fields"),
            )

            "convo.heard" -> ServerMsg.ConvoHeard(
                pane = obj.str("pane") ?: return null,
                text = obj.str("text") ?: return null,
            )

            "convo.said" -> ServerMsg.ConvoSaid(
                pane = obj.str("pane") ?: return null,
                sub = obj.str("sub") ?: return null,
                id = obj.str("id") ?: return null,
                ok = obj.bool("ok") ?: return null,
                text = obj.str("text"),
            )

            "convo.input" -> ServerMsg.ConvoInput(
                pane = obj.str("pane") ?: return null,
                id = obj.str("id") ?: return null,
                state = obj.str("state") ?: return null,
                text = obj.str("text"),
            )

            "claude.hooks" -> ServerMsg.ClaudeHooks(
                pane = obj.str("pane") ?: return null,
                state = obj.str("state") ?: return null,
                scope = obj.str("scope"),
                ask = obj.bool("ask") ?: false,
                project = obj.str("project"),
            )

            "managed" -> ServerMsg.Managed(
                op = obj.str("op").orEmpty(),
                ok = obj.bool("ok") ?: false,
                id = obj.str("id"),
                rid = obj.str("rid"),
                code = obj.str("code"),
                message = obj.str("message"),
                layout = obj["layout"] as? JsonObject,
                held = obj.bool("held"),
                detail = obj["detail"] as? JsonObject,
                resumable = obj["resumable"]?.let { obj.decodeList<StoredConversation>("resumable") },
                resumeRecords = obj["resumable"]
                    ?.takeIf { obj.str("op") == ManageOp.NativeResumable.OP }
                    ?.let { obj.decodeList<ResumeRecord>("resumable") },
                worktrees = obj["worktrees"]?.let { obj.decodeList<Worktree>("worktrees") },
                installed = obj.bool("installed"),
                history = obj["history"]?.let { obj.decodeList<HistoryEntry>("history") },
                more = obj.bool("more"),
                hits = obj["hits"]?.let(::searchHits),
                total = obj.int("total"),
                stopped = obj.str("stopped"),
                unread = obj.int("unread"),
                sha = obj.str("sha"),
                url = obj.str("url"),
                agents = obj["agents"]?.let { obj.decodeList<AwayAgent>("agents") },
                summary = obj.decode<AwaySummary>("summary"),
                pulls = obj.decode<Pulls>("pulls"),
                pull = obj.decode<BranchPull>("pull"),
                autos = obj.decode<Autos>("autos"),
                about = obj.decode<AutoAbout>("about"),
                would = obj["would"]?.let { json.decodeFromJsonElement(AutoWouldList, it) },
                pane = obj.str("pane"),
                queued = obj.str("queued"),
            )

            "hold.lost" -> ServerMsg.HoldLost(obj.str("pane") ?: return null)

            "caps" -> ServerMsg.NodeCaps(
                node = obj.str("node").orEmpty(),
                agentKinds = obj.strings("agent_kinds"),
                sessions = obj.decodeList<SessionInfo>("sessions"),
                nativeAgents = obj["native_agents"]?.let { obj.strings("native_agents") },
            )

            "error" -> ServerMsg.Failure(
                code = obj.str("code") ?: "bad_request",
                message = obj.str("message").orEmpty(),
                pane = obj.str("pane"),
                node = obj.str("node"),
            )

            "prefs" -> ServerMsg.Prefs(
                panes = (obj["panes"] as? JsonObject)?.mapValues { (_, value) ->
                    PanePrefs(
                        (value as? JsonObject)?.mapNotNull { (key, item) ->
                            (item as? JsonPrimitive)?.contentOrNull?.let { key to it }
                        }?.toMap() ?: emptyMap(),
                    )
                } ?: emptyMap(),
            )

            "fleet.book" -> ServerMsg.FleetBook(
                recent = obj.decodeList<FleetCommand>("recent"),
                saved = obj.decodeList<FleetCommand>("saved"),
            )

            "approvals" -> ServerMsg.Approvals(obj.decodeList<Approval>("items"))

            "notice" -> ServerMsg.Noticed(obj.decode<Notice>("note") ?: return null)

            "prs" -> ServerMsg.PullsTold(obj.decode<Pulls>("pulls") ?: return null)

            "visits" -> ServerMsg.Visits(
                obj.decode<Map<String, Long>>("at").orEmpty(),
                obj.decode<List<List<Long>>>("rests")?.filter { it.size == 2 }?.map { (from, to) -> Rest(from, to) },
            )

            "pong" -> ServerMsg.Pong(obj.int("n") ?: 0)

            "paste.more" -> ServerMsg.PasteMore(obj.int("rid") ?: return null, obj.int("n") ?: 0)

            "paste.stop" -> ServerMsg.PasteStop(obj.int("rid") ?: return null)

            "docker.detail" -> ServerMsg.DockerDetail(obj.int("rid") ?: return null, obj["detail"] as? JsonObject ?: return null)

            "docker.error" -> ServerMsg.DockerError(obj.int("rid") ?: return null, obj.str("code").orEmpty(), obj.str("message").orEmpty())

            // --- The conversation seam's frames. A node that predates them never sends them, and
            // a `t` this build does not know decodes to null: the additive rule in both directions.

            "convo.abilities" -> ServerMsg.ConvoAbilities(
                pane = obj.str("pane") ?: return null,
                abilities = obj.decode<Abilities>("abilities") ?: Abilities(),
            )

            "convo.live" -> ServerMsg.ConvoLive(
                pane = obj.str("pane") ?: return null,
                live = obj.decode<LiveTurn>("live") ?: LiveTurn(),
            )

            "convo.sub.live" -> ServerMsg.ConvoSubLive(
                pane = obj.str("pane") ?: return null,
                sub = obj.str("sub") ?: return null,
                live = obj.decode<LiveTurn>("live") ?: LiveTurn(),
            )

            "convo.thought" -> ServerMsg.ConvoThought(
                pane = obj.str("pane") ?: return null,
                sub = obj.str("sub"),
                id = obj.str("id") ?: return null,
                start = obj.bool("start") ?: false,
                text = obj.str("text").orEmpty(),
            )

            "convo.piece" -> ServerMsg.ConvoPiece(
                pane = obj.str("pane") ?: return null,
                sub = obj.str("sub"),
                turn = obj.str("turn") ?: return null,
                block = obj.int("block") ?: return null,
                at = obj.long("at") ?: return null,
                text = obj.str("text").orEmpty(),
                next = obj.long("next"),
                gone = obj.bool("gone") ?: false,
            )

            "convo.tasks" -> ServerMsg.ConvoTasks(
                pane = obj.str("pane") ?: return null,
                tasks = obj.decodeList<Task>("tasks"),
            )

            "convo.task" -> ServerMsg.ConvoTask(
                pane = obj.str("pane") ?: return null,
                id = obj.str("id") ?: return null,
                at = obj.long("at") ?: 0,
                text = obj.str("text").orEmpty(),
                start = obj.bool("start") ?: false,
                ended = obj.decode<TaskEnd>("ended"),
            )

            "convo.state" -> ServerMsg.ConvoState(
                pane = obj.str("pane") ?: return null,
                state = obj.str("state") ?: "idle",
            )

            "convo.trouble" -> ServerMsg.ConvoTrouble(
                pane = obj.str("pane") ?: return null,
                trouble = obj.decode<Trouble>("trouble"),
            )

            "convo.session" -> ServerMsg.ConvoSession(
                pane = obj.str("pane") ?: return null,
                facts = obj.decode<SessionFacts>("facts") ?: return null,
            )

            "convo.controls" -> ServerMsg.ConvoControls(
                pane = obj.str("pane") ?: return null,
                controls = obj.decodeList<Control>("controls"),
            )

            "convo.actions" -> ServerMsg.ConvoActions(
                pane = obj.str("pane") ?: return null,
                actions = obj.decodeList<Action>("actions"),
            )

            "convo.limits" -> ServerMsg.ConvoLimits(
                pane = obj.str("pane") ?: return null,
                limits = obj.decode<Limits>("limits") ?: Limits(),
            )

            "convo.context" -> ServerMsg.ConvoContext(
                pane = obj.str("pane") ?: return null,
                context = obj.decode<ContextUse>("context") ?: return null,
            )

            "convo.suggested" -> ServerMsg.ConvoSuggested(
                pane = obj.str("pane") ?: return null,
                kind = obj.str("kind") ?: "commands",
                query = obj.str("query").orEmpty(),
                items = obj.decodeList<Suggestion>("items"),
            )

            "convo.acted" -> ServerMsg.ConvoActed(
                pane = obj.str("pane") ?: return null,
                action = obj.str("action").orEmpty(),
                ok = obj.bool("ok") ?: false,
                text = obj.str("text"),
            )

            else -> null
        }
    }

    fun encode(msg: ClientMsg): String = json.encodeToString(JsonObject.serializer(), element(msg))

    private fun element(msg: ClientMsg): JsonObject = when (msg) {
        is ClientMsg.Watch -> buildJsonObject {
            put("t", "watch")
            put("pane", msg.pane)
            put("scrollback", msg.scrollback)
            put("conversation", msg.conversation)
            msg.reflow?.let { put("reflow", buildJsonObject { put("cols", it) }) }
        }

        is ClientMsg.Unwatch -> buildJsonObject {
            put("t", "unwatch")
            put("pane", msg.pane)
        }

        ClientMsg.NoticesWatch -> buildJsonObject { put("t", "notices.watch") }

        ClientMsg.NoticesUnwatch -> buildJsonObject { put("t", "notices.unwatch") }

        ClientMsg.PullsWatch -> buildJsonObject { put("t", "prs.watch") }

        ClientMsg.PullsUnwatch -> buildJsonObject { put("t", "prs.unwatch") }

        is ClientMsg.DockerWatch -> buildJsonObject {
            put("t", "docker.watch")
            put("rid", msg.rid)
            put("node", msg.node)
            put("id", msg.id)
        }

        is ClientMsg.DockerUnwatch -> buildJsonObject {
            put("t", "docker.unwatch")
            put("rid", msg.rid)
        }

        is ClientMsg.InputText -> buildJsonObject {
            put("t", "input")
            put("pane", msg.pane)
            put("text", msg.text)
            if (msg.typed) put("typed", true)
            if (msg.paste) put("paste", true)
            msg.id?.let { put("id", it) }
            msg.queue?.let { put("when", it) }
        }

        is ClientMsg.InputUnqueue -> buildJsonObject {
            put("t", "input.unqueue")
            put("pane", msg.pane)
            put("id", msg.id)
        }

        is ClientMsg.InputB64 -> buildJsonObject {
            put("t", "input")
            put("pane", msg.pane)
            put("b64", msg.b64)
        }

        is ClientMsg.InputKeys -> buildJsonObject {
            put("t", "input")
            put("pane", msg.pane)
            put("keys", buildJsonArray { msg.keys.forEach { add(JsonPrimitive(it)) } })
            if (msg.typed) put("typed", true)
        }

        is ClientMsg.Answer -> buildJsonObject {
            put("t", "answer")
            put("pane", msg.pane)
            put("key", msg.key)
            msg.id?.let { put("id", it) }
            msg.text?.let { put("text", it) }
            // The seam's own answer, where the source takes more than a key and a line. Absent is
            // what every answer carried before this, and a node that has never heard of the
            // field decodes exactly the frame it decoded before.
            msg.reply?.let { put("reply", json.encodeToJsonElement(it)) }
        }

        is ClientMsg.AnswerSubmit -> buildJsonObject {
            put("t", "answer.submit")
            put("pane", msg.pane)
            msg.id?.let { put("id", it) }
        }

        is ClientMsg.DoneRead ->
            buildJsonObject {
                put("t", "done.read")
                put("pane", msg.pane)
                msg.at?.let { put("at", it) }
            }

        is ClientMsg.ConvoLoad -> buildJsonObject {
            put("t", "convo.load")
            put("pane", msg.pane)
            msg.before?.let { put("before", it) }
        }

        is ClientMsg.Find -> buildJsonObject {
            put("t", "find")
            put("pane", msg.pane)
            put("query", msg.query)
            put("backward", msg.backward)
            msg.from?.let { put("from", it) }
        }

        is ClientMsg.ConvoFind -> buildJsonObject {
            put("t", "convo.find")
            put("pane", msg.pane)
            put("query", msg.query)
        }

        is ClientMsg.ConvoSub -> buildJsonObject {
            put("t", "convo.sub")
            put("pane", msg.pane)
            put("id", msg.id)
            msg.before?.let { put("before", it) }
        }

        is ClientMsg.ConvoThink -> buildJsonObject {
            put("t", "convo.think")
            put("pane", msg.pane)
            msg.sub?.let { put("sub", it) }
            put("id", msg.id)
            put("open", msg.open)
        }

        is ClientMsg.ConvoWhole -> buildJsonObject {
            put("t", "convo.whole")
            put("pane", msg.pane)
            msg.sub?.let { put("sub", it) }
            put("turn", msg.turn)
            put("block", msg.block)
            put("at", msg.at)
        }

        is ClientMsg.ConvoSay -> buildJsonObject {
            put("t", "convo.say")
            put("pane", msg.pane)
            put("sub", msg.sub)
            put("text", msg.text)
            put("id", msg.id)
        }

        is ClientMsg.ConvoSteer -> buildJsonObject {
            put("t", "convo.steer")
            put("pane", msg.pane)
            put("steer", msg.steer)
            msg.text?.let { put("text", it) }
        }

        is ClientMsg.ConvoSet -> buildJsonObject {
            put("t", "convo.set")
            put("pane", msg.pane)
            put("control", msg.control)
            put("value", msg.value)
        }

        is ClientMsg.ConvoAct -> buildJsonObject {
            put("t", "convo.act")
            put("pane", msg.pane)
            put("action", msg.action)
            put("args", msg.args)
        }

        is ClientMsg.ConvoFollow -> buildJsonObject {
            put("t", "convo.follow")
            put("pane", msg.pane)
            put("id", msg.id)
            put("from", msg.from)
        }

        is ClientMsg.ConvoSuggest -> buildJsonObject {
            put("t", "convo.suggest")
            put("pane", msg.pane)
            put("kind", msg.kind)
            put("query", msg.query)
        }

        is ClientMsg.Paste -> buildJsonObject {
            put("t", "paste")
            put("pane", msg.pane)
            put("b64", msg.b64)
            msg.name?.let { put("name", it) }
            if (!msg.typed) put("typed", false)
            msg.id?.let { put("id", it) }
        }

        is ClientMsg.PasteOpen -> buildJsonObject {
            put("t", "paste.open")
            put("rid", msg.rid)
            put("pane", msg.pane)
            put("size", msg.size)
            msg.name?.let { put("name", it) }
            if (!msg.typed) put("typed", false)
            msg.id?.let { put("id", it) }
        }

        is ClientMsg.PasteChunk -> buildJsonObject {
            put("t", "paste.chunk")
            put("rid", msg.rid)
            put("b64", msg.b64)
        }

        is ClientMsg.SetPrefs -> buildJsonObject {
            put("t", "prefs")
            put("pane", msg.pane)
            put("prefs", buildJsonObject { msg.prefs.forEach { (k, v) -> put(k, v) } })
        }

        ClientMsg.Resync -> buildJsonObject { put("t", "resync") }

        is ClientMsg.Approve -> buildJsonObject {
            put("t", "approve")
            put("id", msg.id)
            put("decision", msg.decision.wire)
        }

        is ClientMsg.Ping -> buildJsonObject {
            put("t", "ping")
            put("n", msg.n)
        }

        is ClientMsg.Manage -> buildJsonObject {
            put("t", "manage")
            put("op", msg.request.op)
            msg.request.fields().forEach { (k, v) -> put(k, v) }
            msg.rid?.let { put("rid", it) }
        }

        ClientMsg.RequestCaps -> buildJsonObject { put("t", "caps") }
    }

    private fun JsonObject.prim(key: String): JsonPrimitive? = (this[key] as? JsonPrimitive)

    private fun JsonObject.str(key: String): String? = prim(key)?.contentOrNull

    private fun JsonObject.int(key: String): Int? = prim(key)?.intOrNull

    private fun JsonObject.long(key: String): Long? = prim(key)?.longOrNull

    private fun JsonObject.bool(key: String): Boolean? = prim(key)?.booleanOrNull

    private fun JsonObject.strings(key: String): List<String> = (this[key] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull } ?: emptyList()

    private inline fun <reified T> JsonObject.decode(key: String): T? {
        val e = this[key] ?: return null
        return runCatching { json.decodeFromJsonElement<T>(e) }.getOrNull()
    }

    private inline fun <reified T> JsonObject.decodeList(key: String): List<T> {
        val arr = this[key] as? JsonArray ?: return emptyList()
        return arr.mapNotNull { e ->
            runCatching { json.decodeFromJsonElement<T>(e) }.getOrNull()
        }
    }
}
