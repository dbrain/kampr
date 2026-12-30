package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

enum class SplitDirection(val wire: String) { Right("right"), Down("down") }

enum class DockerAction(val wire: String) {
    Detail("detail"),
    Shell("shell"),
    Start("start"),
    Stop("stop"),
    Restart("restart"),
    Kill("kill"),
    Remove("remove"),
    Adopt("adopt"),
    Release("release"),
}

enum class HooksScope(val wire: String) { User("user"), Project("project") }

enum class ZoomMode(val wire: String) { Toggle("toggle"), On("on"), Off("off") }

// `Once` resizes and hands the PTY straight back; `Hold` keeps the claim so the size survives on a
// pane a desk is attached to, which restores its own geometry the moment a controller lets go;
// `Release` gives a hold up. Off by default everywhere — a held pane is one the desk cannot reshape.
enum class SizeMode(val wire: String) {
    Once("once"),
    Hold("hold"),

    // `Hold` with an owner and an undo: the node ties it to this websocket, so it ends when
    // the socket does however it ends, and letting go puts the pane back (ADR 0013).
    Match("match"),

    // `Match` for a view smaller than a desk: the node enlarges only the dimensions the pane is
    // short of, and holds nothing when it is short of none.
    Grow("grow"),
    Release("release"),
}

// The smallest pane the node will produce, mirrored from `crates/kampr-node/src/manage.rs` so the
// client can grey a control out rather than offer one the node refuses. A resize on a headless pane
// persists, so fitting a pane to a small screen would leave it that narrow for every other client.
const val MIN_PANE_COLS = 80
const val MIN_PANE_ROWS = 24

// Workspaces, tabs, agents, worktrees and layouts are made as Kampr sessions unless an op says
// otherwise: a node routes one with no `provider` and no herdr `at` to Kampr, so herdr's are asked
// for by name.
const val PROVIDER_HERDR = "herdr"

// One type per op, because `Map<String, String?>` could express four of them: `ratio` is a float,
// `env` an object, `args` an array and `layout` a nested tree. Field names and shapes here are the
// ones `crates/kampr-node/src/manage.rs` deserialises.
sealed interface ManageOp {
    val op: String

    data class WorkspaceCreate(
        val node: String,
        val label: String? = null,
        val cwd: String? = null,
        val env: Map<String, String> = emptyMap(),
        val command: String? = null,
        val provider: String? = null,
    ) : ManageOp {
        override val op: String get() = "workspace.create"
    }

    // `at` is a workspace id. The node accepts a tab or pane id too and derives the workspace.
    data class TabCreate(
        val at: String,
        val label: String? = null,
        val cwd: String? = null,
        val provider: String? = null,
    ) : ManageOp {
        override val op: String get() = "tab.create"
    }

    data class PaneSplit(
        val at: String,
        val direction: SplitDirection,
        val ratio: Double? = null,
        val cwd: String? = null,
    ) : ManageOp {
        override val op: String get() = "pane.split"
    }

    data class PaneZoom(val at: String, val mode: ZoomMode = ZoomMode.Toggle) : ManageOp {
        override val op: String get() = "pane.zoom"
    }

    // The one op that reshapes a pane. `cols`/`rows` are absent on a `Release`, which names no
    // size because it is only letting go of one.
    data class PaneSize(
        val at: String,
        val cols: Int? = null,
        val rows: Int? = null,
        val mode: SizeMode = SizeMode.Once,
    ) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "pane.size"
        }
    }

    // A null label clears a pane's; a tab or a workspace refuses it with bad_request.
    data class Rename(val at: String, val label: String?) : ManageOp {
        override val op: String get() = "rename"
    }

    // `group` is the operator's *second* press. herdr refuses to break a worktree group up, so the
    // first close comes back as `workspace_group_close_required` carrying the node's count of what
    // would go, and this is what is sent once they have read it. Never defaulted true: one press
    // would then close workspaces they never named.
    data class Close(val at: String, val group: Boolean = false) : ManageOp {
        override val op: String get() = "close"
    }

    data class Focus(val at: String) : ManageOp {
        override val op: String get() = "focus"
    }

    // Herdr's starts in the pane `at` names. A Kampr one starts in the directory and the workspace of
    // the Kampr pane `at` names, split beside it with a `direction`, or on its own on `node`.
    data class AgentStart(
        val kind: String,
        val at: String? = null,
        val name: String? = null,
        val args: List<String> = emptyList(),
        val node: String? = null,
        val workspace: String? = null,
        val cwd: String? = null,
        val provider: String? = null,
        val direction: SplitDirection? = null,
    ) : ManageOp {
        override val op: String get() = "agent.start"
    }

    data class WorktreeCreate(
        val node: String,
        val branch: String,
        val base: String? = null,
        val cwd: String? = null,
        val label: String? = null,
        val provider: String? = null,
    ) : ManageOp {
        override val op: String get() = "worktree.create"
    }

    data class WorktreeOpen(
        val node: String,
        val path: String,
        val cwd: String? = null,
        val label: String? = null,
        val provider: String? = null,
    ) : ManageOp {
        override val op: String get() = "worktree.open"
    }

    data class WorktreeList(val node: String, val cwd: String, val provider: String? = null) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "worktree.list"
        }
    }

    // `force` is the operator's yes to a `worktree_dirty` refusal, never the first press. `cwd` is its
    // repository, where git is asked about one whose directory is gone.
    data class WorktreeRemove(
        val node: String,
        val path: String,
        val provider: String? = null,
        val force: Boolean = false,
        val cwd: String? = null,
    ) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "worktree.remove"
        }
    }

    data class PaneClear(val at: String) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "pane.clear"
        }
    }

    // Out of its split to stand alone, or beside another session of the same machine.
    data class NativeMove(
        val at: String,
        val beside: String? = null,
        val direction: SplitDirection? = null,
    ) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "native.move"
        }
    }

    data class LeaveWorkspace(val at: String) : ManageOp {
        override val op: String get() = NativeMove.OP
    }

    data class LayoutExport(val at: String) : ManageOp {
        override val op: String get() = "layout.export"
    }

    // Herdr's own split tree, opaque here: an export handed back unchanged, or just its root.
    data class LayoutApply(val at: String, val layout: JsonObject) : ManageOp {
        override val op: String get() = "layout.apply"
    }

    data class SessionCreate(val node: String, val name: String) : ManageOp {
        override val op: String get() = "session.create"
    }

    data class SessionStop(val node: String, val name: String) : ManageOp {
        override val op: String get() = "session.stop"
    }

    // One command on one host, as part of a fan-out. `cohort` is assigned by the client because a
    // run spans hosts and no single node can name one.
    //
    // `command` is the line the operator typed, handed to the host's own shell, so `&&`, `|`, `;`,
    // quotes and globs mean there what they mean in their terminal. It is **additive beside**
    // `args`, which older clients still send and which is still an argv `exec`ed with nothing in
    // front of it — a node that receives both takes `command`, because only a client that knows
    // about it sends it. A node too old to know the field answers that `fleet.run` needs `args`,
    // which is a refusal the operator can read rather than a command half-run.
    data class FleetRun(
        val node: String,
        val cohort: String,
        val command: String,
        val cwd: String? = null,
        val tags: List<String> = emptyList(),
    ) : ManageOp {
        override val op: String get() = "fleet.run"
    }

    data class FleetStop(val at: String) : ManageOp {
        override val op: String get() = "fleet.stop"
    }

    // Drops a *finished* run from the board. The node refuses a live one — forgetting it would
    // leave nothing reading its pty and nobody able to answer it.
    data class FleetForget(val at: String) : ManageOp {
        override val op: String get() = "fleet.forget"
    }

    // Keeps a command in the node's fleet book: by `entry` when the operator pressed one already
    // in the book, by `args` when they typed it. Promotion by id rather than by argv because
    // re-deriving "the same command" from a re-typed line is a second chance to disagree, and a
    // disagreement here means the command in the history *and* in Saved.
    //
    // Nothing about it runs anything: this op only writes the line down. What runs a remembered
    // command is the **Run** button on its own row, which fans it out on one press and says on the
    // press how many machines that is — see `RunSheet`.
    data class FleetSave(
        val entry: String? = null,
        val args: List<String> = emptyList(),
        val cwd: String? = null,
        val label: String? = null,
    ) : ManageOp {
        override val op: String get() = "fleet.save"
    }

    // Removes one book entry, history or saved. The rule that keeps credentials out of the
    // automatic half is a reduction rather than a filter, so this is the part that actually holds.
    data class FleetDrop(val entry: String) : ManageOp {
        override val op: String get() = "fleet.drop"
    }

    // The hub's own, so it names no `node` to be routed by.
    data class HerdOrder(val nodes: List<String>) : ManageOp {
        override val op: String get() = "herd.order"
    }

    // The hub's own as well: `node` names the machine tagged, and is never routed to. An empty
    // list clears them.
    data class HerdTags(val node: String, val tags: List<String>) : ManageOp {
        override val op: String get() = "herd.tags"
    }

    // Somebody looked at this pane (docs/36 §3). It writes nothing to it.
    data class HerdVisit(val at: String) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "herd.visit"
        }
    }

    // A session Kampr keeps itself, with no herdr behind it (docs/17). `node` routes it the way it
    // routes every other create, because `at` is only sent with `desk`; a null `command` with no
    // `args` is the host's login shell.
    data class NativeCreate(
        val node: String,
        val command: String? = null,
        val args: List<String> = emptyList(),
        val cwd: String? = null,
        val label: String? = null,
        val desk: Boolean = false,
        val at: String? = null,
        val workspace: String? = null,
    ) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "native.create"
        }
    }

    data class NativeClose(val at: String) : ManageOp {
        override val op: String get() = "native.close"
    }

    // The node refuses a live one, as `fleet.forget` does.
    data class NativeForget(val at: String) : ManageOp {
        override val op: String get() = "native.forget"
    }

    data class NativeDesk(val at: String) : ManageOp {
        override val op: String get() = "native.desk"
    }

    // docs/18. `node` routes it as it routes `native.create`; the node turns it into muffit's own
    // `POST /sessions` and answers with the new pane's id: a Kampr session running muffit's TUI on
    // it when `terminal`, else the session's own pane.
    data class MuffitCreate(
        val node: String,
        val prompt: String?,
        val cwd: String? = null,
        val terminal: Boolean = false,
    ) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "muffit.create"
        }
    }

    // docs/19. `id` is the container's full id; the node runs the op against its own docker.
    // `since`: the last `docker.detail` answer's cursor, so the next carries only what moved.
    data class Docker(val action: DockerAction, val node: String, val id: String, val since: String? = null) : ManageOp {
        override val op: String get() = "docker.${action.wire}"
    }

    // docs/21. A conversation with no terminal, answered with its `c:` pane's id. `prompt` is
    // sent once a pane opens it, after the node's billing check.
    data class ClaudeCreate(val node: String, val cwd: String?, val prompt: String?) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "claude.create"
        }
    }

    // docs/25: what a boot left on `node` that a person may run again, running one, and dropping
    // one unrun. `id` is the record's, from the list.
    data class NativeResumable(val node: String) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "native.resumable"
        }
    }

    // docs/28: `claude mcp add` on that node, so Claude there can reach the herd.
    data class McpInstall(val node: String) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "mcp.install"
        }
    }

    data class NativeResume(val node: String, val id: String) : ManageOp {
        override val op: String get() = "native.resume"
    }

    data class NativeResumeDismiss(val node: String, val id: String) : ManageOp {
        override val op: String get() = "native.resume.dismiss"
    }

    data class ClaudeResumable(val node: String, val cwd: String?) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "claude.resumable"
        }
    }

    data class ClaudeResume(val node: String, val id: String) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "claude.resume"
        }
    }

    // Stops the headless Claude and starts `claude -r` on its conversation in a Kampr session.
    // `interrupt` is the operator's yes to a `busy` refusal, never the first press.
    data class ClaudeToTerminal(val at: String, val interrupt: Boolean = false) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "claude.to_terminal"
        }
    }

    // The reverse, under the same `busy` rule.
    data class ClaudeFromTerminal(val at: String, val interrupt: Boolean = false) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "claude.from_terminal"
        }
    }

    data class ClaudeEnd(val at: String) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "claude.end"
        }
    }

    data class ClaudeHooksInstall(val at: String, val mode: HooksScope) : ManageOp {
        override val op: String get() = "claude.hooks.install"
    }

    data class ClaudeHooksDecline(val at: String) : ManageOp {
        override val op: String get() = "claude.hooks.decline"
    }

    // docs/30. Both reads: a read-only device and an agent's grant may send them.
    data class HistoryList(
        val node: String,
        val query: String? = null,
        val grant: String? = null,
        val ids: List<String> = emptyList(),
        val before: Long? = null,
        val limit: Int? = null,
    ) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "history.list"
        }
    }

    // One of `SearchKind`'s ops. A newer one with the same `ask` stops the one before.
    data class Search(override val op: String, val node: String, val query: String, val ask: String) : ManageOp

    // docs/35. `since` is unix seconds.
    data class AwayDigest(val node: String, val since: Long) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "away.digest"
        }
    }

    // A small model on that machine's own Claude login, only ever because somebody pressed for it.
    data class AwaySummary(val at: String, val since: Long) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "away.summary"
        }
    }

    // docs/37. `fresh` asks GitHub however new the last answer is.
    data class PullsList(val node: String, val fresh: Boolean = false) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "prs.list"
        }
    }

    // The pull request of one branch. `repo` is as a repository's summary names it.
    data class PullOne(val node: String, val repo: String, val branch: String, val fresh: Boolean = false) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "prs.one"
        }
    }

    // `name` is a repository or an organisation, and no mode clears what was set.
    data class PullsNotify(val node: String, val name: String, val mode: PullNotify?) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "prs.notify"
        }
    }

    data class PullsSeen(val node: String, val urls: List<String>) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "prs.seen"
        }
    }

    // Replaces the pane's tags whole, so an empty list is how they are cleared.
    data class PaneTags(val at: String, val tags: List<String>) : ManageOp {
        override val op: String get() = OP

        companion object {
            const val OP = "pane.tags"
        }
    }
}

fun ManageOp.fields(): JsonObject = buildJsonObject {
    fun opt(key: String, value: String?) {
        if (value != null) put(key, value)
    }
    when (this@fields) {
        is ManageOp.WorkspaceCreate -> {
            put("node", node)
            opt("label", label)
            opt("cwd", cwd)
            if (env.isNotEmpty()) {
                put("env", buildJsonObject { env.forEach { (k, v) -> put(k, v) } })
            }
            opt("command", command)
            opt("provider", provider)
        }

        is ManageOp.TabCreate -> {
            put("at", at)
            opt("label", label)
            opt("cwd", cwd)
            opt("provider", provider)
        }

        is ManageOp.PaneSplit -> {
            put("at", at)
            put("direction", direction.wire)
            if (ratio != null) put("ratio", JsonPrimitive(ratio))
            opt("cwd", cwd)
        }

        is ManageOp.PaneZoom -> {
            put("at", at)
            put("mode", mode.wire)
        }

        is ManageOp.PaneSize -> {
            put("at", at)
            if (cols != null) put("cols", JsonPrimitive(cols))
            if (rows != null) put("rows", JsonPrimitive(rows))
            // Omitted when it is the default, matching the fixture's plain `pane.size` case.
            if (mode != SizeMode.Once) put("mode", mode.wire)
        }

        is ManageOp.Rename -> {
            put("at", at)
            put("label", label?.let(::JsonPrimitive) ?: JsonNull)
        }

        is ManageOp.Close -> {
            put("at", at)
            if (group) put("group", true)
        }

        is ManageOp.Focus -> put("at", at)

        is ManageOp.AgentStart -> {
            opt("at", at)
            put("kind", kind)
            opt("node", node)
            opt("workspace", workspace)
            opt("cwd", cwd)
            opt("name", name)
            if (args.isNotEmpty()) put("args", buildJsonArray { args.forEach { add(JsonPrimitive(it)) } })
            opt("provider", provider)
            opt("direction", direction?.wire)
        }

        is ManageOp.WorktreeCreate -> {
            put("node", node)
            put("branch", branch)
            opt("base", base)
            opt("cwd", cwd)
            opt("label", label)
            opt("provider", provider)
        }

        is ManageOp.WorktreeOpen -> {
            put("node", node)
            put("path", path)
            opt("cwd", cwd)
            opt("label", label)
            opt("provider", provider)
        }

        is ManageOp.WorktreeList -> {
            put("node", node)
            put("cwd", cwd)
            opt("provider", provider)
        }

        is ManageOp.WorktreeRemove -> {
            put("node", node)
            put("path", path)
            opt("provider", provider)
            if (force) put("force", true)
            opt("cwd", cwd)
        }

        is ManageOp.PaneClear -> put("at", at)

        is ManageOp.NativeMove -> {
            put("at", at)
            opt("beside", beside)
            opt("direction", direction?.wire)
        }

        is ManageOp.LeaveWorkspace -> {
            put("at", at)
            put("workspace", JsonNull)
        }

        is ManageOp.LayoutExport -> put("at", at)

        is ManageOp.LayoutApply -> {
            put("at", at)
            put("layout", layout)
        }

        is ManageOp.SessionCreate -> {
            put("node", node)
            put("name", name)
        }

        is ManageOp.FleetRun -> {
            put("node", node)
            put("cohort", cohort)
            put("command", command)
            opt("cwd", cwd)
            if (tags.isNotEmpty()) put("tags", strings(tags))
        }

        is ManageOp.FleetStop -> put("at", at)

        is ManageOp.FleetForget -> put("at", at)

        is ManageOp.FleetSave -> {
            // `entry` and not `at`: `at` is routed, and a book entry names no host, so putting one
            // there would send this op down a mesh link looking for the node that owns it.
            opt("entry", entry)
            if (args.isNotEmpty()) put("args", buildJsonArray { args.forEach { add(JsonPrimitive(it)) } })
            opt("cwd", cwd)
            opt("label", label)
        }

        is ManageOp.FleetDrop -> put("entry", entry)

        is ManageOp.HerdOrder -> put("nodes", buildJsonArray { nodes.forEach { add(JsonPrimitive(it)) } })

        is ManageOp.HerdTags -> {
            put("node", node)
            put("tags", strings(tags))
        }

        is ManageOp.HerdVisit -> put("at", at)

        is ManageOp.NativeCreate -> {
            put("node", node)
            opt("command", command)
            if (args.isNotEmpty()) put("args", buildJsonArray { args.forEach { add(JsonPrimitive(it)) } })
            opt("cwd", cwd)
            opt("label", label)
            if (desk) {
                put("desk", true)
                opt("at", at)
            }
            opt("workspace", workspace)
        }

        is ManageOp.NativeClose -> put("at", at)

        is ManageOp.NativeForget -> put("at", at)

        is ManageOp.NativeDesk -> put("at", at)

        is ManageOp.MuffitCreate -> {
            put("node", node)
            opt("cwd", cwd)
            opt("prompt", prompt)
            if (terminal) put("terminal", true)
        }

        is ManageOp.SessionStop -> {
            put("node", node)
            put("name", name)
        }

        is ManageOp.Docker -> {
            put("node", node)
            put("id", id)
            since?.let { put("since", it) }
        }

        is ManageOp.ClaudeHooksInstall -> {
            put("at", at)
            put("mode", mode.wire)
        }

        is ManageOp.ClaudeHooksDecline -> put("at", at)

        is ManageOp.ClaudeCreate -> {
            put("node", node)
            opt("cwd", cwd)
            opt("prompt", prompt)
        }

        is ManageOp.ClaudeResumable -> {
            put("node", node)
            opt("cwd", cwd)
        }

        is ManageOp.NativeResumable -> put("node", node)

        is ManageOp.McpInstall -> put("node", node)

        is ManageOp.NativeResume -> {
            put("node", node)
            put("id", id)
        }

        is ManageOp.NativeResumeDismiss -> {
            put("node", node)
            put("id", id)
        }

        is ManageOp.ClaudeResume -> {
            put("node", node)
            put("id", id)
        }

        is ManageOp.ClaudeToTerminal -> {
            put("at", at)
            if (interrupt) put("interrupt", true)
        }

        is ManageOp.ClaudeFromTerminal -> {
            put("at", at)
            if (interrupt) put("interrupt", true)
        }

        is ManageOp.ClaudeEnd -> put("at", at)

        is ManageOp.HistoryList -> {
            put("node", node)
            opt("query", query)
            opt("grant", grant)
            if (ids.isNotEmpty()) put("ids", strings(ids))
            if (before != null) put("before", JsonPrimitive(before))
            if (limit != null) put("limit", JsonPrimitive(limit))
        }

        is ManageOp.Search -> {
            put("node", node)
            put("query", query)
            put("ask", ask)
        }

        is ManageOp.AwayDigest -> {
            put("node", node)
            put("since", since.toString())
        }

        is ManageOp.AwaySummary -> {
            put("at", at)
            put("since", since.toString())
        }

        is ManageOp.PullsList -> {
            put("node", node)
            if (fresh) put("mode", "fresh")
        }

        is ManageOp.PullOne -> {
            put("node", node)
            put("name", repo)
            put("args", strings(listOf(branch)))
            if (fresh) put("mode", "fresh")
        }

        is ManageOp.PullsNotify -> {
            put("node", node)
            put("name", name)
            opt("mode", mode?.wire)
        }

        is ManageOp.PullsSeen -> {
            put("node", node)
            put("args", strings(urls))
        }

        is ManageOp.PaneTags -> {
            put("at", at)
            put("tags", strings(tags))
        }

        is GitOp -> git(this@fields)

        is AutoOp -> auto(this@fields)
    }
}

private fun strings(items: List<String>) = buildJsonArray { items.forEach { add(JsonPrimitive(it)) } }

// One worktree `worktree.list` lists. `open` is a pane whose session is in it, `gone` one whose
// directory has been deleted, `commits` those no branch or tag has, and `ignored` what git ignores in
// it, in the node's words.
@Immutable
@Serializable
data class Worktree(
    val path: String,
    val branch: String? = null,
    val main: Boolean = false,
    val dirty: Boolean = false,
    val open: String? = null,
    val gone: Boolean = false,
    val commits: Int = 0,
    val ignored: String? = null,
)

// One conversation `claude.resumable` lists: Claude's own session id, where it ran, and its first
// prompt.
@Serializable
data class StoredConversation(val id: String, val cwd: String? = null, val title: String? = null)

// One command `native.resumable` lists (docs/25): run as a list, never through a shell, so it is
// shown escaped by `displayArgv`. With `shell` it is a shell nobody registered, brought back under
// what it last showed; `ended` is in seconds.
@Immutable
@Serializable
data class ResumeRecord(
    val id: String,
    val label: String? = null,
    val argv: List<String> = emptyList(),
    val cwd: String? = null,
    val shell: Boolean = false,
    val ended: Long? = null,
    val workspace: String? = null,
)

// Herdr's id grammar, which the node re-derives on every op: `w3` is a workspace, `w3:t1` a tab,
// `w3:p2` a pane, all prefixed with the node id.
fun workspaceIdOf(paneId: String): String {
    val node = paneId.substringBefore('/')
    val local = paneId.substringAfter('/').substringBefore(':')
    return "$node/$local"
}
