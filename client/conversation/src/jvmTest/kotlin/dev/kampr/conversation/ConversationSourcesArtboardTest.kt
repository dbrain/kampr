package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.v2.runSkikoComposeUiTest
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.theme.BrutalistFamily
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.PhosphorFamily
import dev.kampr.shared.theme.SoftFamily
import dev.kampr.shared.theme.ThemeFamily
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.WarmFamily
import dev.kampr.shared.theme.on
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.wire.Abilities
import dev.kampr.shared.wire.Billing
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ContextUse
import dev.kampr.shared.wire.Control
import dev.kampr.shared.wire.Facets
import dev.kampr.shared.wire.PendingOption
import dev.kampr.shared.wire.Queued
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.SessionFacts
import dev.kampr.shared.wire.Task
import dev.kampr.shared.wire.Turn
import dev.kampr.shared.wire.Wire
import kotlinx.serialization.json.JsonPrimitive
import org.jetbrains.skia.EncodedImageFormat
import org.jetbrains.skia.Image
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val OUT = File("build/artboards/sources")

private enum class SourceFrame(val width: Int, val height: Int, val density: Float, val scale: TypeScale, val bars: SafeArea) {
    Portrait(390, 844, 2.625f, TypeScale.Phone, SafeArea(top = 44.dp, bottom = 46.dp)),
    Landscape(844, 390, 2f, TypeScale.Phone, SafeArea(top = 0.dp, bottom = 24.dp, left = 44.dp)),
    Desktop(1280, 800, 1.5f, TypeScale.Desk, SafeArea(0.dp, 0.dp)),
}

// Headless Claude: the full control surface.
private val HEADLESS_ABILITIES = Abilities(
    input = listOf("slash", "mention", "queuenext", "sendnow", "unqueue", "files", "images"),
    steer = listOf("interrupt"),
    asks = listOf("permission", "always", "edit_input", "question", "free_text", "plan"),
    streams = listOf("text", "task_output", "sub_live"),
    facts = listOf("account", "billing", "limits", "context"),
    lifecycle = listOf("end"),
)

private val HEADLESS_CONTROLS = listOf(
    Control(id = "fast", label = "Fast mode", kind = "toggle", value = JsonPrimitive(false)),
    Control(
        id = "model",
        label = "Model",
        kind = "select",
        value = JsonPrimitive("sonnet"),
        options = listOf(
            dev.kampr.shared.wire.ControlOption("sonnet", "Claude Sonnet"),
            dev.kampr.shared.wire.ControlOption("haiku", "Claude Haiku"),
            dev.kampr.shared.wire.ControlOption("opus", "Claude Opus"),
        ),
    ),
    Control(
        id = "permission",
        label = "Permissions",
        kind = "select",
        value = JsonPrimitive("default"),
        options = listOf(
            dev.kampr.shared.wire.ControlOption("default", "Default"),
            dev.kampr.shared.wire.ControlOption("plan", "Plan"),
            dev.kampr.shared.wire.ControlOption("acceptEdits", "Accept edits"),
            dev.kampr.shared.wire.ControlOption("bypassPermissions", "Bypass"),
        ),
    ),
)

// Codex: minimal surface — text stream, interrupt, queue.
private val CODEX_ABILITIES = Abilities(
    input = listOf("queuenext"),
    steer = listOf("interrupt"),
    asks = listOf("permission"),
    streams = listOf("text"),
    facts = listOf("limits"),
    lifecycle = listOf("end"),
)

private val MUFFIT_ABILITIES = Abilities(
    input = listOf("images", "slash", "unqueue"),
    steer = listOf("interrupt"),
    asks = listOf("permission", "free_text"),
    streams = listOf("text"),
    facts = listOf("billing", "limits", "context", "cost", "trouble"),
    lifecycle = listOf("end"),
)

// Terminal Claude: the TUI's surface — no input (the terminal handles it), full asks.
private val TERMINAL_ABILITIES = Abilities(
    input = emptyList(),
    steer = emptyList(),
    asks = listOf("permission", "always", "edit_input", "question", "free_text", "plan"),
    streams = listOf("text", "task_output", "sub_live"),
    facts = listOf("trouble"),
    lifecycle = emptyList(),
)

private val WORKING_TURNS = listOf(
    Turn("w-1", "user", null, listOf(Block.Md("Find the bug and fix it, correctness before speed."))),
    Turn(
        "w-2",
        "assistant",
        null,
        listOf(
            Block.Md("Now let me add the helpers after `tile4x4_kc_add`:"),
            Block.Tool("read", "crates/model/src/ops.rs", 21, "done"),
            Block.Tool("edit", "crates/model/src/ops.rs", 1, "done"),
            Block.Md("The profile run finished. Let me read the measurement:"),
            Block.Tool("bash", "cd /home/dbrain/dev/bloomery && grep -A8 profile out.log", 0, "done"),
        ),
    ),
)

private val EXCHANGE_CONTROLS = HEADLESS_CONTROLS.map {
    if (it.id == "permission") it.copy(value = JsonPrimitive("bypassPermissions")) else it
}

private val EXCHANGE = listOf(
    Turn("e-1", "user", "2026-11-28T09:00:00Z", listOf(Block.Md("Add a changelog line for the conversation pane."))),
    Turn(
        "e-2",
        "assistant",
        "2026-11-28T09:00:01Z",
        listOf(
            Block.Tool("Read", "/home/u/kampr/CHANGELOG.md", 40, "done"),
            Block.Tool("Edit", "/home/u/kampr/CHANGELOG.md", 1, "done"),
            Block.Diff("/home/u/kampr/CHANGELOG.md", "@@ -1 +1,3 @@\n-old\n+one\n+two\n+three"),
        ),
    ),
    Turn("e-3", "assistant", "2026-11-28T09:01:05Z", listOf(Block.Md("Added it, with **two** lines under *Changed*:\n\n- the flat transcript\n- the composer card"))),
    Turn("e-4", "user", "2026-11-28T09:02:00Z", listOf(Block.Md("Now check it on every theme"))),
    Turn(
        "e-5",
        "assistant",
        "2026-11-28T09:02:02Z",
        listOf(
            Block.Md("I'll hand the themes to two workers."),
            Block.Tool("Task", "Check Phosphor and Warm", 3, "done"),
            Block.Sub("s1", "Explore", "Check Phosphor and Warm"),
            Block.Code(null, "both fine", "output"),
            Block.Tool("Task", "Check Brutalist", null, "running"),
            Block.Sub("s2", "Explore", "Check Brutalist"),
            Block.Tool("Bash", "make check", 4, "error"),
            Block.Code("sh", "make check"),
        ),
    ),
)

private val RUN = listOf(
    Turn("r-1", "user", "2026-11-28T09:00:00Z", listOf(Block.Md("Find where the width is read."))),
    Turn(
        "r-2",
        "assistant",
        "2026-11-28T09:00:01Z",
        listOf(
            Block.Tool("Grep", "fn width", 12, "done"),
            Block.Code(null, "a.rs:1", "output"),
            Block.Tool("Read", "/home/u/kampr/crates/kampr-core/src/width.rs", 210, "done"),
            Block.Code(null, "fn width() {}", "output"),
            Block.Tool("Bash", "cargo test -p kampr-core width -- --nocapture --test-threads=1", 40, "error"),
            Block.Code(null, "boom", "output"),
            Block.Tool("mcp__linear__list_issues", null, 3, "done"),
            Block.Code(null, "[]", "output"),
        ),
    ),
    Turn("r-3", "assistant", "2026-11-28T09:00:40Z", listOf(Block.Md("It is read in `width.rs`."))),
)

private val LONG = listOf(
    Turn("l-1", "user", "2026-11-28T09:00:00Z", listOf(Block.Md(List(9) { "stack frame $it at dev.kampr.conversation.Something.kt:${it * 7}" }.joinToString("\n")))),
    Turn(
        "l-2",
        "assistant",
        "2026-11-28T09:00:09Z",
        listOf(
            Block.Md("## What broke\n\nThe pane reads the **outer** box.\n\n| theme | before | after |\n|---|---|---|\n| soft | 12 | 14 |\n| warm | 11 | 14 |\n\n> a quoted line\n\n1. first\n2. second"),
            Block.Code("kotlin", "val inset = LocalSafeArea.current.bottom\nif (inset > 0.dp) draw()"),
            Block.Md("Done."),
        ),
    ),
)

private fun sourceStore(
    abilities: Abilities,
    controls: List<Control> = emptyList(),
    agent: String = "claude",
    turns: List<Turn> = listOf(
        Turn("h-1", "user", null, listOf(Block.Md("What can you do?"))),
        Turn("h-2", "assistant", null, listOf(Block.Md("I'm ready. Ask me anything."))),
    ),
): KamprStore = KamprStore().also { store ->
    store.accept(
        ServerMsg.Convo(PANE_ID, "h-2", false, turns),
    )
    store.accept(ServerMsg.ConvoAbilities(PANE_ID, abilities))
    if (controls.isNotEmpty()) {
        store.accept(ServerMsg.ConvoControls(PANE_ID, controls))
    }
    store.accept(
        ServerMsg.ConvoSession(
            PANE_ID,
            SessionFacts(
                id = "s1",
                cwd = "/tmp",
                model = "sonnet",
            ),
        ),
    )
    // A herd frame so the pane info is present.
    store.accept(
        ServerMsg.Herd(
            nodes = emptyList(),
            panes = listOf(
                dev.kampr.shared.wire.PaneInfo(
                    id = PANE_ID,
                    nodeId = "01JNODE",
                    workspace = "demo",
                    tab = "1",
                    cwd = "/tmp",
                    agent = agent,
                    agentStatus = "idle",
                    cols = 80,
                    rows = 24,
                    hasConversation = true,
                    converses = true,
                ),
            ),
        ),
    )
}

@OptIn(ExperimentalTestApi::class)
private fun shoot(name: String, frame: SourceFrame, family: ThemeFamily = SoftFamily, ground: Ground = Ground.Dark, act: ComposeUiTest.() -> Unit = {}, content: @Composable () -> Unit) {
    val file = File(OUT, "$name-${frame.name.lowercase()}.png")
    runSkikoComposeUiTest(Size(frame.width * frame.density, frame.height * frame.density), Density(frame.density)) {
        mainClock.autoAdvance = false
        setContent {
            CompositionLocalProvider(
                LocalTokens provides tokensFor(family.on(ground), frame.scale, ground),
                LocalSafeArea provides frame.bars,
                LocalPaneIo provides RecordingIo,
                LocalConnectionStatus provides ConnectionStatus.Live("full"),
            ) {
                Box(Modifier.fillMaxSize()) { content() }
            }
        }
        mainClock.advanceTimeBy(800)
        act()
        mainClock.advanceTimeBy(800)
        file.parentFile.mkdirs()
        file.writeBytes(requireNotNull(Image.makeFromBitmap(captureToImage().asSkiaBitmap()).encodeToData(EncodedImageFormat.PNG)).bytes)
    }
}

@OptIn(ExperimentalTestApi::class)
class ConversationSourcesArtboardTest {
    @Test
    fun theFourSourcesRenderTheirDeclaredSurface() {
        val sources = listOf(
            "headless-claude" to { sourceStore(HEADLESS_ABILITIES, HEADLESS_CONTROLS, agent = "claude") },
            "codex" to { sourceStore(CODEX_ABILITIES, agent = "codex") },
            "muffit" to { sourceStore(MUFFIT_ABILITIES, agent = "muffit") },
            "terminal-claude" to { sourceStore(TERMINAL_ABILITIES, agent = "claude") },
        )
        for ((name, make) in sources) {
            for (frame in SourceFrame.entries) {
                val store = make()
                val info = demoInfo(
                    agent = if (name == "codex") {
                        "codex"
                    } else if (name == "muffit") {
                        "muffit"
                    } else {
                        "claude"
                    },
                    status = "idle",
                    converses = true,
                )
                shoot(name, frame) { ConversationView(store.pane(PANE_ID), info, Modifier.fillMaxSize()) }
            }
        }
    }

    @Test
    fun aWholeExchangeInEveryTheme() {
        for (frame in SourceFrame.entries) {
            for (family in listOf(SoftFamily, PhosphorFamily, WarmFamily, BrutalistFamily)) {
                for (ground in Ground.entries) {
                    val store = sourceStore(HEADLESS_ABILITIES, EXCHANGE_CONTROLS, turns = EXCHANGE)
                    store.accept(ServerMsg.ConvoState(PANE_ID, "running"))
                    store.accept(ServerMsg.ConvoContext(PANE_ID, ContextUse(48_000, 200_000)))
                    shoot("exchange-${family.id.key}-${ground.name.lowercase()}", frame, family, ground) {
                        ConversationView(store.pane(PANE_ID), demoInfo(status = "working", converses = true), Modifier.fillMaxSize())
                    }
                }
            }
        }
    }

    private class Scene(val name: String, val turns: List<Turn> = EXCHANGE, val frames: List<ServerMsg> = emptyList(), val draft: String = "", val act: ComposeUiTest.() -> Unit = {})

    @Test
    fun theStatesAReaderMeets() {
        val running = ServerMsg.ConvoState(PANE_ID, "running")
        val press = { label: String ->
            { test: ComposeUiTest ->
                assertEquals(
                    true,
                    test.onAllNodesWithContentDescription(label, substring = true)
                        .fetchSemanticsNodes()
                        .firstOrNull()
                        ?.config
                        ?.get(SemanticsActions.OnClick)
                        ?.action
                        ?.invoke(),
                )
                Unit
            }
        }
        val scenes = listOf(
            Scene("typed-while-running", frames = listOf(running), draft = "and then run the client gate too"),
            Scene("typed-long", draft = List(6) { "line ${it + 1} of a longer reply with enough words to wrap on a phone" }.joinToString("\n")),
            Scene("queued", frames = listOf(running, ServerMsg.ConvoFacets(PANE_ID, Facets(queued = listOf(Queued("and then run the client gate too"), Queued("then stop")))))),
            Scene("call-open", frames = listOf(running), act = { press("what was sent to Bash")(this) }),
            Scene("run-folded", turns = RUN),
            Scene("run-open", turns = RUN, act = { press("Show 4 tool calls")(this) }),
            Scene("reply-folded", act = { press("Put away the reply")(this) }),
            Scene(
                "ask",
                frames = listOf(
                    running,
                    ServerMsg.Pending(PANE_ID, "Edit crates/kampr-core/src/width.rs?", listOf(PendingOption("1", "Yes, make this edit"), PendingOption("2", "Yes, and do not ask again for this file"), PendingOption("3", "No")), source = "screen"),
                ),
            ),
            Scene("long", turns = LONG),
            Scene("settings", act = { press("Permissions, ")(this) }),
            Scene("empty", turns = emptyList()),
        )
        for (scene in scenes) {
            for (frame in SourceFrame.entries) {
                val store = sourceStore(HEADLESS_ABILITIES, EXCHANGE_CONTROLS, turns = scene.turns)
                store.accept(ServerMsg.ConvoContext(PANE_ID, ContextUse(48_000, 200_000)))
                scene.frames.forEach(store::accept)
                val pane = store.pane(PANE_ID)
                pane.draft = scene.draft
                shoot("state-${scene.name}", frame, act = scene.act) {
                    ConversationView(pane, demoInfo(status = "working", converses = true), Modifier.fillMaxSize())
                }
            }
        }
    }

    @Test
    fun aWorkingMuffitPaneOverThePhonesBars() {
        val tasks = listOf(Task("w1", "worker", title = "Scout the repo"), Task("j1", "shell", title = "cargo build --release -p bloomery-model"))
        val shapes = listOf("none" to emptyList(), "one" to tasks.take(1), "two" to tasks, "ended" to tasks.map { it.copy(state = "ended") })
        for (frame in SourceFrame.entries) {
            for ((name, running) in shapes) {
                val store = sourceStore(MUFFIT_ABILITIES, agent = "muffit", turns = WORKING_TURNS)
                store.accept(
                    ServerMsg.ConvoSession(
                        PANE_ID,
                        SessionFacts("s1", model = "Swift-1.5-Qwen3.8-27B-SC4.00-H5-V6", billing = Billing(provider = "beefy")),
                    ),
                )
                store.accept(ServerMsg.ConvoContext(PANE_ID, ContextUse(12_400, 32_000)))
                store.accept(ServerMsg.ConvoState(PANE_ID, "running"))
                store.accept(ServerMsg.ConvoTasks(PANE_ID, running))
                shoot("muffit-working-open-$name", frame, act = {
                    assertEquals(true, onAllNodesWithContentDescription("Show the activity").fetchSemanticsNodes().first().config[SemanticsActions.OnClick].action?.invoke())
                }) {
                    ConversationView(store.pane(PANE_ID), demoInfo(agent = "muffit", status = "working", converses = true), Modifier.fillMaxSize())
                }
                shoot("muffit-working-$name", frame) {
                    ConversationView(store.pane(PANE_ID), demoInfo(agent = "muffit", status = "working", converses = true), Modifier.fillMaxSize())
                }
            }
        }
    }

    @Test
    fun aWorkerThatCanBeWrittenTo() {
        val worker = listOf(
            Turn("k-1", "user", "2026-11-28T09:00:00Z", listOf(Block.Md("Find where the width is read, and fix the fallback."))),
            Turn(
                "k-2",
                "assistant",
                "2026-11-28T09:00:04Z",
                listOf(
                    Block.Md("I'll start at the reader and work outwards."),
                    Block.Tool("grep", "fn width", 12, "done"),
                    Block.Tool("read", "crates/kampr-core/src/width.rs", 210, "done"),
                    Block.Md("It is read once, in `width.rs`, and the fallback is the **outer** box."),
                ),
            ),
        )
        val running = listOf(Task("s1", "worker", title = "Check Phosphor and Warm"))
        for (frame in SourceFrame.entries) {
            for (scene in listOf("empty", "typed", "sending", "delivered", "refused", "unseen", "finished", "readonly")) {
                val store = sourceStore(MUFFIT_ABILITIES.copy(input = MUFFIT_ABILITIES.input + "workers"), agent = "muffit", turns = EXCHANGE)
                store.accept(ServerMsg.ConvoTasks(PANE_ID, if (scene == "finished") emptyList() else running))
                store.accept(ServerMsg.Convo(PANE_ID, null, false, worker, fresh = true, sub = "s1"))
                val pane = store.pane(PANE_ID)
                val state = pane.sub("s1")
                if (scene == "typed") state.draft = "and leave the tests alone"
                if (scene in listOf("sending", "delivered", "refused", "unseen")) {
                    state.sends.sent("Use the inner box, and leave the tests alone.", state.turns, emptyList(), true, System.currentTimeMillis().toDouble(), "m1")
                }
                when (scene) {
                    "delivered" -> state.sends.said("m1", true, null)
                    "refused" -> state.sends.said("m1", false, "the worker s1 cannot be messaged: it has finished (completed)")
                    "unseen" -> state.sends.dropped()
                }
                val io = object : PaneIo by RecordingIo {
                    override val readOnly = scene == "readonly"
                }
                val open: ComposeUiTest.() -> Unit = {
                    assertTrue(
                        onAllNodesWithContentDescription("Open the conversation with Explore — Check Phosphor and Warm")
                            .fetchSemanticsNodes().first().config[SemanticsActions.OnClick].action!!.invoke(),
                    )
                }
                shoot("worker-$scene", frame, act = open) {
                    CompositionLocalProvider(LocalPaneIo provides io) {
                        ConversationView(pane, demoInfo(agent = "muffit", status = "working", converses = true), Modifier.fillMaxSize())
                    }
                }
            }
        }
    }

    @Test
    fun aMessageSaysWhereItStandsAndWhatCanBeDoneAboutIt() {
        for (frame in SourceFrame.entries) {
            val store = sourceStore(MUFFIT_ABILITIES.copy(input = MUFFIT_ABILITIES.input + "unqueue"), agent = "muffit", turns = EXCHANGE)
            store.accept(ServerMsg.ConvoState(PANE_ID, "running"))
            val pane = store.pane(PANE_ID)
            val states = listOf("queued", "withdrawing", "kept", "refused")
            for (state in states) {
                pane.sends.sent("please queue up phase 2 if not already", pane.turns, emptyList(), true, System.currentTimeMillis().toDouble(), state)
                if (state == "withdrawing") pane.sends.withdrawing(state)
            }
            store.accept(ServerMsg.ConvoInput(PANE_ID, "queued", "queued"))
            store.accept(ServerMsg.ConvoInput(PANE_ID, "kept", "kept", "muffit had already taken it"))
            store.accept(ServerMsg.ConvoInput(PANE_ID, "refused", "refused", "muffit did not take the message: connection refused"))
            shoot("sends", frame) {
                ConversationView(pane, demoInfo(agent = "muffit", status = "working", converses = true), Modifier.fillMaxSize())
            }
        }
    }

    @Test
    fun theSessionSheetListsTheCommandsAsRows() {
        val actions = """{"t":"convo.actions","pane":"$PANE_ID","actions":[
            {"id":"compact","label":"/compact","detail":"Summarise the conversation so far to free up context","args":[]},
            {"id":"cost","label":"/cost","detail":"Show this session's tokens and cost","args":[]},
            {"id":"revert","label":"/revert","detail":"Put back every file this session changed","args":[],"confirm":"Every file this session changed goes back to how it was."},
            {"id":"changesets","label":"/changesets","detail":"List the turns that changed files","args":[]},
            {"id":"rewind","label":"/rewind","detail":"Go back to an earlier changeset or message","args":[{"name":"changeset","label":"Changeset","required":false,"options":[]},{"name":"to_seq","label":"Message","required":false,"options":[]}]},
            {"id":"btw","label":"/btw","detail":"Ask an aside that stays out of the history","args":[{"name":"question","label":"Question","required":true,"options":[]}]},
            {"id":"fork","label":"/fork","detail":"Fork the conversation into a new session","args":[]}]}"""
        for (frame in SourceFrame.entries) {
            val store = sourceStore(HEADLESS_ABILITIES, emptyList(), agent = "muffit")
            store.accept(requireNotNull(Wire.decode(actions)))
            shoot("muffit-sheet", frame) {
                SessionSheet(store.pane(PANE_ID), RecordingIo, Breakpoint.Portrait, onDismiss = {})
            }
        }
    }

    @Test
    fun theSessionSheetDrawsTheDeclaredControls() {
        for (frame in SourceFrame.entries) {
            val store = sourceStore(HEADLESS_ABILITIES, HEADLESS_CONTROLS, agent = "claude")
            shoot("headless-claude-sheet", frame) {
                SessionSheet(store.pane(PANE_ID), RecordingIo, Breakpoint.Portrait, onDismiss = {})
            }
        }
    }
}
