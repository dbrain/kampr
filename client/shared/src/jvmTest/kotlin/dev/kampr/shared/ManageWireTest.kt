package dev.kampr.shared

import dev.kampr.shared.wire.AutoAct
import dev.kampr.shared.wire.AutoOp
import dev.kampr.shared.wire.AutoRule
import dev.kampr.shared.wire.AutoTest
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.DockerAction
import dev.kampr.shared.wire.HooksScope
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PROVIDER_HERDR
import dev.kampr.shared.wire.SizeMode
import dev.kampr.shared.wire.SplitDirection
import dev.kampr.shared.wire.Wire
import dev.kampr.shared.wire.ZoomMode
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.fail

// `crates/kampr-node/tests/manage_wire.rs` asserts the node deserialises this exact file. Every
// seam defect in this project came from both sides agreeing with each other and neither agreeing
// with the wire, so neither side owns the fixture.
private const val FIXTURE = "crates/kampr-node/tests/fixtures/manage-ops.json"

class ManageWireTest {
    private val cases: Map<String, JsonObject> by lazy {
        var dir = File(".").absoluteFile
        repeat(5) {
            val candidate = File(dir, FIXTURE)
            if (candidate.isFile) {
                return@lazy (Wire.json.parseToJsonElement(candidate.readText()) as JsonObject)
                    .mapValues { (_, v) -> v as JsonObject }
            }
            dir = dir.parentFile ?: return@repeat
        }
        fail("could not find $FIXTURE from ${File(".").absolutePath}")
    }

    private val ops: Map<String, ManageOp> = mapOf(
        "auto.set" to AutoOp.SetRule(
            "01JNODE",
            AutoRule(
                name = "Review it",
                on = listOf("pr.asked"),
                `when` = listOf(AutoTest("repo", "like", "megaport/*")),
                `do` = listOf(
                    AutoAct("notify"),
                    AutoAct("run", node = "01JFAR", args = listOf("llm-pr-review", "{url}"), cwd = "~/src"),
                    AutoAct("prompt", pane = "01JFAR/n:4", text = "Look at {url}"),
                ),
                start = "tap",
                once = true,
                until = 4102444800,
                about = "https://github.com/a/b/pull/1",
            ),
        ),
        "workspace.create" to ManageOp.WorkspaceCreate(
            node = "01JNODE",
            label = "kampr",
            cwd = "/home/dbrain/dev/kampr",
            env = mapOf("RUST_LOG" to "debug", "KAMPR_ENV" to "probe"),
        ),
        "workspace.create.bare" to ManageOp.WorkspaceCreate(node = "01JNODE"),
        "tab.create" to ManageOp.TabCreate("01JNODE/w3", "tests", "/home/dbrain/dev/kampr"),
        "pane.split" to ManageOp.PaneSplit("01JNODE/w3:p2", SplitDirection.Right, 0.35),
        "pane.zoom" to ManageOp.PaneZoom("01JNODE/w3:p2", ZoomMode.Toggle),
        "pane.size" to ManageOp.PaneSize("01JNODE/w3:p2", cols = 200, rows = 50),
        "pane.size.hold" to ManageOp.PaneSize(
            at = "01JNODE/w3:p2",
            cols = 200,
            rows = 50,
            mode = SizeMode.Hold,
        ),
        "pane.size.match" to ManageOp.PaneSize(
            at = "01JNODE/w3:p2",
            cols = 200,
            rows = 50,
            mode = SizeMode.Match,
        ),
        "pane.size.grow" to ManageOp.PaneSize(
            at = "01JNODE/w3:p2",
            cols = 45,
            rows = 50,
            mode = SizeMode.Grow,
        ),
        "pane.size.release" to ManageOp.PaneSize("01JNODE/w3:p2", mode = SizeMode.Release),
        "rename" to ManageOp.Rename("01JNODE/w3:p2", "build"),
        "rename.clear" to ManageOp.Rename("01JNODE/w3:p2", null),
        "close" to ManageOp.Close("01JNODE/w3:t1"),
        "focus" to ManageOp.Focus("01JNODE/w3"),
        "agent.start" to ManageOp.AgentStart(
            at = "01JNODE/w3:p2",
            kind = "claude",
            name = "reviewer",
            args = listOf("--model", "opus"),
        ),
        "worktree.create" to ManageOp.WorktreeCreate(
            node = "01JNODE",
            branch = "feat/mesh-auth",
            base = "main",
            cwd = "/home/dbrain/dev/kampr",
            label = "mesh-auth",
        ),
        "worktree.open" to ManageOp.WorktreeOpen("01JNODE", "/home/dbrain/dev/kampr-feat-x"),
        "worktree.list" to ManageOp.WorktreeList("01JNODE", "/home/dbrain/dev/kampr"),
        "worktree.remove" to ManageOp.WorktreeRemove("01JNODE", "/home/dbrain/dev/kampr-feat-x", cwd = "/home/dbrain/dev/kampr"),
        "worktree.remove.force" to ManageOp.WorktreeRemove("01JNODE", "/home/dbrain/dev/kampr-feat-x", PROVIDER_HERDR, force = true),
        "pane.clear" to ManageOp.PaneClear("01JNODE/w3:p2"),
        "native.move" to ManageOp.NativeMove("01JNODE/n:01k8native"),
        "native.move.beside" to ManageOp.NativeMove("01JNODE/n:01k8native", "01JNODE/n:01k9native", SplitDirection.Down),
        "native.move.leave" to ManageOp.LeaveWorkspace("01JNODE/n:01k8native"),
        "agent.start.beside" to ManageOp.AgentStart(kind = "claude", at = "01JNODE/n:01k8native", direction = SplitDirection.Right),
        "layout.export" to ManageOp.LayoutExport("01JNODE/w3:t1"),
        "layout.apply" to ManageOp.LayoutApply(
            at = "01JNODE/w3:t1",
            layout = Wire.json.parseToJsonElement(
                """{"root":{"type":"split","direction":"right","ratio":0.5,
                   "children":[{"type":"pane"},{"type":"pane"}]}}""",
            ) as JsonObject,
        ),
        "session.create" to ManageOp.SessionCreate("01JNODE", "agents"),
        "session.stop" to ManageOp.SessionStop("01JNODE", "agents"),
        "fleet.save" to ManageOp.FleetSave(args = listOf("kampr", "update"), label = "update everything"),
        "fleet.save.entry" to ManageOp.FleetSave(entry = "01JBOOK"),
        "fleet.drop" to ManageOp.FleetDrop("01JBOOK"),
        "herd.order" to ManageOp.HerdOrder(listOf("01JPEER", "01JNODE")),
        "herd.tags" to ManageOp.HerdTags("01JPEER", listOf("work", "gpu")),
        "native.create" to ManageOp.NativeCreate(
            node = "01JNODE",
            command = "claude --resume",
            cwd = "/home/dbrain/dev/kampr",
            label = "review",
        ),
        "native.create.args" to ManageOp.NativeCreate(node = "01JNODE", args = listOf("htop", "-d", "10")),
        "native.create.desk" to ManageOp.NativeCreate(node = "01JNODE", desk = true, at = "01JNODE/w3:p2"),
        "native.close" to ManageOp.NativeClose("01JNODE/n:01k8native"),
        "native.forget" to ManageOp.NativeForget("01JNODE/n:01k8native"),
        "native.desk" to ManageOp.NativeDesk("01JNODE/n:01k8native"),
        "history.list" to ManageOp.HistoryList("01JNODE", query = "cargo", grant = "01JGRANT", before = 1765260042, limit = 50),
        "history.list.ids" to ManageOp.HistoryList("01JNODE", ids = listOf("01JNODE/n:01k8native")),
        "history.search" to ManageOp.Search("history.search", "01JNODE", "error: linking", "box"),
        "search.convos" to ManageOp.Search("search.convos", "01JNODE", "relay", "box"),
        "search.files" to ManageOp.Search("search.files", "01JNODE", "relay", "box"),
        "pane.tags" to ManageOp.PaneTags("01JNODE/w3:p2", listOf("deploy", "api")),
        "claude.hooks.install" to ManageOp.ClaudeHooksInstall("01JNODE/w3:p2", HooksScope.User),
        "claude.hooks.install.project" to ManageOp.ClaudeHooksInstall("01JNODE/w3:p2", HooksScope.Project),
        "claude.hooks.decline" to ManageOp.ClaudeHooksDecline("01JNODE/w3:p2"),
    ) + DockerAction.entries.associate { "docker.${it.wire}" to ManageOp.Docker(it, "01JNODE", "f49c60fac115") }

    private fun encoded(op: ManageOp) = Wire.json.parseToJsonElement(Wire.encode(ClientMsg.Manage(op))) as JsonObject

    @Test
    fun everyOpEncodesToTheJsonTheNodeAccepts() {
        assertEquals(cases.keys, ops.keys, "the fixture and the client must cover the same ops")
        for ((name, op) in ops) {
            assertEquals(cases.getValue(name), encoded(op), "$name")
        }
    }

    // The defect this whole seam had: `Map<String, String?>` cannot hold a float, an object, an
    // array or a tree, so four of the ops could not be sent at all.
    @Test
    fun theFourNonStringFieldsAreRealJsonTypes() {
        assertEquals("0.35", encoded(ops.getValue("pane.split"))["ratio"].toString())
        assertEquals(
            """{"RUST_LOG":"debug","KAMPR_ENV":"probe"}""",
            encoded(ops.getValue("workspace.create"))["env"].toString(),
        )
        assertEquals("""["--model","opus"]""", encoded(ops.getValue("agent.start"))["args"].toString())
        assertEquals(
            "right",
            ((encoded(ops.getValue("layout.apply"))["layout"] as JsonObject)["root"] as JsonObject)["direction"]
                .toString().trim('"'),
        )
    }

    // Clearing a pane's label is a null on the wire, not an absent key — the node reads both the
    // same way, but only one of them says what was meant.
    @Test
    fun aClearedLabelIsAnExplicitNull() {
        assertEquals(
            """{"t":"manage","op":"rename","at":"01JNODE/w3:p2","label":null}""",
            Wire.encode(ClientMsg.Manage(ManageOp.Rename("01JNODE/w3:p2", null))),
        )
    }

    // `group` is the operator's second press and the node defaults it false, so an ordinary close
    // must not carry it at all: a client that sent `"group": false` on every close would be
    // indistinguishable on the wire from one that had asked, and the field would stop meaning
    // "they read the count and said yes".
    @Test
    fun anOrdinaryCloseCarriesNoGroupFlagAndTheSecondAskCarriesOnlyThat() {
        assertEquals(
            """{"t":"manage","op":"close","at":"01JNODE/w3"}""",
            Wire.encode(ClientMsg.Manage(ManageOp.Close("01JNODE/w3"))),
        )
        assertEquals(
            """{"t":"manage","op":"close","at":"01JNODE/w3","group":true}""",
            Wire.encode(ClientMsg.Manage(ManageOp.Close("01JNODE/w3", group = true))),
        )
    }

    // A search of the *whole* scrollback, which is why it goes to the node at all: this client
    // holds a window on the history and `pane.read recent` caps at 1000 rows with no offset.
    @Test
    fun aFindCarriesItsDirectionAndOmitsAnAbsentStartingPoint() {
        assertEquals(
            """{"t":"find","pane":"01JNODE/w3:p2","query":"needle","backward":true}""",
            Wire.encode(ClientMsg.Find("01JNODE/w3:p2", "needle")),
        )
        assertEquals(
            """{"t":"find","pane":"01JNODE/w3:p2","query":"needle","backward":false,"from":40}""",
            Wire.encode(ClientMsg.Find("01JNODE/w3:p2", "needle", backward = false, from = 40)),
        )
    }

    @Test
    fun anEmptyEnvIsOmittedRatherThanSentAsAnEmptyObject() {
        assertEquals(
            buildJsonObject {
                put("t", "manage")
                put("op", "workspace.create")
                put("node", "01JNODE")
            },
            encoded(ManageOp.WorkspaceCreate(node = "01JNODE")),
        )
    }
}
