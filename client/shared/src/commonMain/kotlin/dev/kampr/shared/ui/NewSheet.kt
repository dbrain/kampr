package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.navigationevent.NavigationEventInfo
import androidx.navigationevent.compose.NavigationBackHandler
import androidx.navigationevent.compose.rememberNavigationEventState
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.hasDesk
import dev.kampr.shared.model.isNative
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.model.workspaceKey
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.bypassesSafety
import dev.kampr.shared.util.commandLine
import dev.kampr.shared.util.parseArgs
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.PROVIDER_HERDR
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.SessionInfo
import dev.kampr.shared.wire.SplitDirection
import dev.kampr.shared.wire.StoredConversation
import kotlinx.coroutines.delay

private enum class Step { Menu, Workspace, Tab, Worktree, Session, Native, Muffit, Claude, Node }

private enum class Pick { Native, Workspace, Split, Agent, KamprAgent }

private const val AGENT_CHIPS = 5
private val RATIOS = listOf("⅓" to 0.33, "½" to 0.5, "⅔" to 0.67)

// Herdr puts a named session under its config root and on a command line, so the node validates
// the name; refusing it here means the operator sees why instead of eating a `bad_request`.
private val SESSION_NAME = Regex("^[A-Za-z0-9_-]{1,64}$")

// The ops whose ack names something the operator asked to be *made*, and which therefore ends with
// them looking at it. `agent.start` is not one: it runs in a pane that already exists and is
// already what they were looking at. `rename`, `close` and `focus` are not creates at all, and
// `layout.export` answers with the caller's own container.
private const val PANE_SPLIT = "pane.split"
private val OPENS = listOf("workspace.create", "tab.create", PANE_SPLIT, "worktree.", "agent.start", ManageOp.NativeCreate.OP, ManageOp.MuffitCreate.OP, ManageOp.ClaudeCreate.OP, ManageOp.ClaudeResume.OP)

// A shell alias cannot be started by `agent.start` — an alias only exists inside an interactive
// shell — but the argv behind one can, and the node has always forwarded it. Somebody who wants
// `--dangerously-skip-permissions` wants it every launch, so it is kept per harness rather than
// retyped; the sheet prints the resulting command line so a remembered flag is never a silent one.
interface AgentArgs {
    fun get(kind: String): String
    fun remember(kind: String, text: String?)
}

object NoAgentArgs : AgentArgs {
    override fun get(kind: String): String = ""
    override fun remember(kind: String, text: String?) = Unit
}

@Composable
fun NewSheet(
    breakpoint: Breakpoint,
    node: NodeInfo,
    pane: PaneInfo?,
    nodes: List<NodeInfo>,
    caps: ServerMsg.NodeCaps?,
    outcome: ServerMsg.Managed?,
    onManage: (ManageOp) -> Unit,
    onNode: (String) -> Unit,
    onNodePicker: () -> Unit,
    onDismiss: () -> Unit,
    panes: List<PaneInfo> = emptyList(),
    // What the ack said was made, handed on so whoever is holding the herd can open it when the
    // patch carrying its pane lands. Nothing is opened from here: the sheet is gone by then.
    onCreated: (String) -> Unit = {},
    // A split's result is two panes, not one, so where it can be shown whole it goes here instead.
    onSplit: ((source: String, created: String, direction: SplitDirection) -> Unit)? = null,
    onRefreshCaps: () -> Unit = {},
    agentArgs: AgentArgs = NoAgentArgs,
    muffit: Boolean = false,
    // An ask whose answer this sheet has to tell from an older one's: `rid` comes back on its ack.
    onAsk: (ManageOp, rid: String) -> Unit = { op, _ -> onManage(op) },
) {
    val tokens = Kampr.tokens
    var step by remember { mutableStateOf(Step.Menu) }
    val steps = rememberKept(listOf(Step.Menu.name, step.name))
    // Workspace, Tab and Worktree are one form each for both halves of the menu; this is which half
    // opened it, and so whether the op names herdr.
    var viaHerdr by remember { mutableStateOf(false) }
    var workspaceCommand by remember { mutableStateOf(TextFieldValue()) }
    // Kampr's side first wherever the machine keeps sessions; herdr's only where that is all it has.
    var herdrSide by remember(node.id) { mutableStateOf(node.herdrOn && node.native != true) }
    var pick by remember(node.id) { mutableStateOf(if (herdrSide) Pick.Workspace else Pick.Native) }
    var direction by remember { mutableStateOf(SplitDirection.Right) }
    var ratio by remember { mutableStateOf(0.5) }
    var kind by remember { mutableStateOf<String?>(null) }
    var allKinds by remember { mutableStateOf(false) }
    var label by remember { mutableStateOf(TextFieldValue()) }
    var cwd by remember(pane?.cwd) { mutableStateOf(TextFieldValue(pane?.cwd.orEmpty())) }
    var branch by remember { mutableStateOf(TextFieldValue()) }
    var base by remember { mutableStateOf(TextFieldValue()) }
    var sessionName by remember { mutableStateOf(TextFieldValue()) }
    var nativeCommand by remember { mutableStateOf(TextFieldValue()) }
    // On the desk a session is a herdr workspace as well, so it is asked for.
    var nativeDesk by remember { mutableStateOf(false) }
    var muffitPrompt by remember { mutableStateOf(TextFieldValue()) }
    var muffitTerminal by remember { mutableStateOf(true) }
    var claudePrompt by remember { mutableStateOf(TextFieldValue()) }
    var stored by remember(node.id) { mutableStateOf<List<StoredConversation>?>(null) }
    var resumableAsks by remember { mutableIntStateOf(0) }
    var resumableRefusal by remember(node.id) { mutableStateOf<String?>(null) }
    var worktreePath by remember { mutableStateOf(TextFieldValue()) }
    var existingWorktree by remember { mutableStateOf(false) }
    val worktrees = remember(node.id) { WorktreeList() }
    var agentBeside by remember(node.id) { mutableStateOf(false) }
    var agentPane by remember(node.id) { mutableStateOf<String?>(null) }
    var agentName by remember { mutableStateOf(TextFieldValue()) }
    var agentFlags by remember { mutableStateOf(TextFieldValue()) }
    var keepFlags by remember { mutableStateOf(true) }
    val env = remember { mutableStateListOf<Pair<String, String>>() }
    var inFlight by remember { mutableStateOf<String?>(null) }
    var splitting by remember { mutableStateOf<Pair<String, SplitDirection>?>(null) }
    var refusal by remember { mutableStateOf<String?>(null) }

    val peers = nodes.filter { it.id != node.id }
    // An agent starts *in* a pane, and the herd's own + opens this sheet without one. The panes
    // to offer are the ones on the machine the sheet is aimed at: `caps.agentKinds` is that
    // node's answer and a peer's harnesses are its own.
    val ownPanes = if (pane != null) emptyList() else panes.filter { it.nodeId == node.id }
    val agentTarget = pane ?: ownPanes.firstOrNull { it.id == agentPane }
    val kinds = caps?.agentKinds.orEmpty()
    val kamprKinds = caps?.nativeAgents.orEmpty().takeIf { node.native == true }.orEmpty()
    LaunchedEffect(kinds) {
        if (kind == null) kind = kinds.firstOrNull()
    }
    LaunchedEffect(kind) {
        val chosen = kind ?: return@LaunchedEffect
        agentFlags = TextFieldValue(agentArgs.get(chosen))
        keepFlags = true
    }

    // The node is authoritative: the sheet closes on its ack, and the herd redraws from the
    // `herd.patch` that follows — never from anything guessed here.
    //
    // A named session is the exception, and it is why "session doesn't open when done" and
    // "doesn't close when done" were the same report twice. Everything else this sheet makes is
    // a pane or a container, and closing reveals it behind the sheet; a session is its own herdr
    // server that joins the herd as a node with no panes at all, and the only surface that shows
    // one is this sheet's own list. Closing on the ack took the operator away from the single
    // place the result was about to appear — and it appears only if something re-asks, because
    // the list is `caps.sessions` and the node caches that answer.
    LaunchedEffect(outcome) {
        val ack = outcome ?: return@LaunchedEffect
        if (ack.op == ManageOp.ClaudeResumable.OP) {
            // The reply names no directory, so only the rid says it answers the one typed now.
            if (ack.rid != "resumable-$resumableAsks") return@LaunchedEffect
            resumableRefusal = (ack.message ?: ack.code).takeUnless { ack.ok }
            stored = ack.resumable.orEmpty()
            return@LaunchedEffect
        }
        if (ack.op == ManageOp.WorktreeList.OP) {
            worktrees.listed(ack)
            return@LaunchedEffect
        }
        if (ack.op == ManageOp.WorktreeRemove.OP) {
            refusal = worktrees.removed(ack)
            return@LaunchedEffect
        }
        if (ack.op != inFlight) return@LaunchedEffect
        inFlight = null
        when {
            !ack.ok -> refusal = ack.message ?: ack.code

            ack.op.startsWith("session.") -> {
                sessionName = TextFieldValue()
                onRefreshCaps()
            }

            else -> {
                // The whole reason a create op carries an id back. Without this the sheet closed
                // on a workspace that then appeared at the foot of the herd, and the operator had
                // to go and find the thing they had just asked for.
                val made = ack.id?.takeIf { OPENS.any(ack.op::startsWith) }
                val from = splitting?.takeIf { ack.op == PANE_SPLIT }
                when {
                    made == null -> Unit
                    from != null && onSplit != null -> onSplit(from.first, made, from.second)
                    else -> onCreated(made)
                }
                onDismiss()
            }
        }
    }

    // The list is for the directory typed, so it is asked again once typing settles there.
    val resumeIn = cwd.text.trim().ifEmpty { null }
    // A reconnect asks again: an ask that went out as the socket dropped is never answered.
    val live = LocalConnectionStatus.current is ConnectionStatus.Live
    LaunchedEffect(step == Step.Claude, resumeIn, live) {
        if (step != Step.Claude) return@LaunchedEffect
        stored = null
        resumableRefusal = null
        delay(RESUMABLE_SETTLE)
        onAsk(ManageOp.ClaudeResumable(node.id, resumeIn), "resumable-${++resumableAsks}")
    }

    // Every node since 0.1.165 names the ops it takes; one before puts a worktree in a workspace of
    // its own, named after the branch.
    val ownWorkspace = !viaHerdr && node.ops.isEmpty()
    val lists = step == Step.Worktree && existingWorktree && ManageOp.WorktreeList.OP in node.ops
    LaunchedEffect(lists, resumeIn, viaHerdr, live, worktrees.revision) {
        worktrees.reset()
        if (!live) worktrees.unanswered()
        if (!lists || resumeIn == null) return@LaunchedEffect
        delay(RESUMABLE_SETTLE)
        onAsk(ManageOp.WorktreeList(node.id, resumeIn, PROVIDER_HERDR.takeIf { viaHerdr }), worktrees.ask())
    }

    fun run(op: ManageOp) {
        refusal = null
        inFlight = op.op
        onManage(op)
    }

    val nodeId = node.id
    val workspaceId = pane?.workspaceKey
    val provider = PROVIDER_HERDR.takeIf { viaHerdr }
    val kamprPane = pane?.takeIf { it.isNative }
    val trimmedCwd = cwd.text.trim().ifEmpty { null }
    val trimmedLabel = label.text.trim().ifEmpty { null }
    // A kept session is not in a herdr container, so there is nothing of its to split beside.
    val deskAt = pane?.takeUnless { it.isNative }?.id

    val startNative: (() -> Unit)? = if (node.native == true) {
        {
            val desk = nativeDesk && node.hasDesk
            run(
                ManageOp.NativeCreate(
                    nodeId,
                    command = nativeCommand.text.trim().ifEmpty { null },
                    cwd = trimmedCwd,
                    label = trimmedLabel,
                    desk = desk,
                    at = deskAt.takeIf { desk },
                ),
            )
        }
    } else {
        null
    }

    val action: Pair<String, (() -> Unit)?> = when (step) {
        Step.Menu -> when (pick) {
            Pick.Native -> "Start Kampr session" to startNative

            Pick.Workspace -> "Create workspace" to {
                run(ManageOp.WorkspaceCreate(nodeId, cwd = trimmedCwd, provider = PROVIDER_HERDR))
            }

            Pick.Split -> "Split ${direction.wire}" to (
                pane?.let { p ->
                    {
                        splitting = p.id to direction
                        run(ManageOp.PaneSplit(p.id, direction, ratio, trimmedCwd))
                    }
                }
                )

            Pick.Agent -> "Start ${kind ?: "an agent"}" to (
                if (agentTarget != null && kind != null) {
                    {
                        val chosen = kind!!
                        val typed = agentFlags.text.trim()
                        agentArgs.remember(chosen, if (keepFlags) typed.ifEmpty { null } else null)
                        run(
                            ManageOp.AgentStart(
                                kind = chosen,
                                at = agentTarget.id,
                                name = agentName.text.trim().ifEmpty { null },
                                args = parseArgs(typed),
                                provider = PROVIDER_HERDR,
                            ),
                        )
                    }
                } else {
                    null
                }
                )

            Pick.KamprAgent -> "Start ${kind ?: "an agent"}" to kind?.takeIf { it in kamprKinds }?.let { chosen ->
                {
                    run(
                        kamprAgent(nodeId, chosen, kamprPane, agentBeside, parseArgs(agentArgs.get(chosen))),
                    )
                }
            }
        }

        Step.Workspace -> "Create workspace" to {
            run(
                if (viaHerdr) {
                    ManageOp.WorkspaceCreate(nodeId, trimmedLabel, trimmedCwd, env.filter { it.first.isNotBlank() }.toMap(), provider = PROVIDER_HERDR)
                } else {
                    ManageOp.WorkspaceCreate(nodeId, trimmedLabel, trimmedCwd, command = workspaceCommand.text.trim().ifEmpty { null })
                },
            )
        }

        Step.Tab -> "Create tab" to (
            workspaceId?.takeIf { (kamprPane != null) == !viaHerdr }?.let { at ->
                { run(ManageOp.TabCreate(at, trimmedLabel, trimmedCwd, provider)) }
            }
            )

        Step.Worktree -> if (existingWorktree) {
            "Open worktree" to (
                worktreePath.text.trim().ifEmpty { null }?.let { path ->
                    { run(ManageOp.WorktreeOpen(nodeId, path, trimmedCwd, trimmedLabel, provider)) }
                }
                )
        } else {
            "Create worktree" to (
                branch.text.trim().ifEmpty { null }?.let { b ->
                    { run(ManageOp.WorktreeCreate(nodeId, b, base.text.trim().ifEmpty { null }, trimmedCwd, trimmedLabel, provider)) }
                }
                )
        }

        Step.Session -> "Start session" to (
            sessionName.text.trim().takeIf { SESSION_NAME.matches(it) }?.let { n ->
                { run(ManageOp.SessionCreate(nodeId, n)) }
            }
            )

        Step.Native -> "Start Kampr session" to startNative

        Step.Claude -> "Start conversation" to {
            run(ManageOp.ClaudeCreate(nodeId, trimmedCwd, claudePrompt.text.trim().ifEmpty { null }))
        }

        Step.Muffit -> {
            val prompt = muffitPrompt.text.trim().ifEmpty { null }
            val start: () -> Unit = { run(ManageOp.MuffitCreate(nodeId, prompt, trimmedCwd, muffitTerminal)) }
            // A TUI opens on nothing; a session in the background is only its first message.
            "Start muffit session" to start.takeIf { prompt != null || muffitTerminal }
        }

        // The rows are the action: picking one is the whole step, and a button under them would
        // be one that is never the thing to press.
        Step.Node -> "" to null
    }

    // Deeper than the sheet's own handler in `SystemBack`, so this is the one that answers while
    // a step is open: back walks the sheet's ladder before it closes the sheet.
    val stepBack = {
        if (worktrees.removing == null) step = Step.Menu
        worktrees.remove(null)
        refusal = null
    }
    NavigationBackHandler(
        state = rememberNavigationEventState(NavigationEventInfo.None),
        isBackEnabled = step != Step.Menu,
        onBackCompleted = stepBack,
    )

    BottomSheet(breakpoint, onDismiss) {
        worktrees.removing?.let { tree ->
            val going = worktrees.going != null
            RemoveWorktreePage(tree, worktrees.dirty, going, viaHerdr, breakpoint != Breakpoint.Portrait, stepBack, onDismiss) {
                refusal = null
                val op = ManageOp.WorktreeRemove(nodeId, tree.path, provider, worktrees.dirty != null, worktrees.repository)
                onAsk(op, worktrees.askRemoval())
            }
            return@BottomSheet
        }
        SheetHeader(
            title = when (step) {
                Step.Menu -> "New"
                Step.Workspace -> if (viaHerdr) "Herdr workspace" else "Workspace"
                Step.Tab -> if (viaHerdr) "Herdr tab" else "Tab"
                Step.Worktree -> if (viaHerdr) "Herdr worktree" else "Worktree"
                Step.Session -> "Named session"
                Step.Native -> "Kampr session"
                Step.Muffit -> "Muffit session"
                Step.Claude -> CLAUDE_CARD
                Step.Node -> "Machine"
            },
            subtitle = listOfNotNull("On ${node.name}", pane?.workspace).joinToString(" · "),
            onBack = if (step == Step.Menu) null else stepBack,
            onClose = onDismiss,
            compact = breakpoint == Breakpoint.Landscape,
        )

        // Each rung scrolls on its own, so going back up finds the menu where it was left.
        steps.Keep(step.name) {
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
                when (step) {
                    Step.Menu -> Menu(
                        breakpoint = breakpoint,
                        herdrSide = herdrSide,
                        onSide = { herdr ->
                            herdrSide = herdr
                            pick = if (herdr) Pick.Workspace else Pick.Native
                        },
                        nodes = nodes,
                        node = node,
                        pane = pane,
                        peers = peers,
                        kinds = kinds,
                        allKinds = allKinds,
                        kind = kind,
                        pick = pick,
                        direction = direction,
                        ratio = ratio,
                        sessions = caps?.sessions.orEmpty(),
                        muffit = muffit,
                        kamprKinds = kamprKinds,
                        kamprPane = kamprPane,
                        onStep = { next, herdr ->
                            step = next
                            viaHerdr = herdr
                            refusal = null
                        },
                        onPick = { pick = it },
                        onDirection = {
                            direction = it
                            pick = Pick.Split
                        },
                        onRatio = { ratio = it },
                        onKind = {
                            kind = it
                            pick = Pick.Agent
                        },
                        onKamprKind = {
                            kind = it
                            pick = Pick.KamprAgent
                        },
                        kamprLaunch = kind?.takeIf { pick == Pick.KamprAgent }?.let { commandLine(it, parseArgs(agentArgs.get(it))) },
                        agentBeside = agentBeside,
                        onAgentBeside = { agentBeside = it },
                        onMoreKinds = { allKinds = true },
                        agentPanes = ownPanes,
                        agentTarget = agentTarget,
                        agentPane = agentPane,
                        onAgentPane = {
                            agentPane = it
                            pick = Pick.Agent
                        },
                        agentName = agentName,
                        onAgentName = { agentName = it },
                        agentFlags = agentFlags,
                        onAgentFlags = { agentFlags = it },
                        keepFlags = keepFlags,
                        onKeepFlags = { keepFlags = it },
                    )

                    Step.Node -> Fields {
                        for (machine in nodes) {
                            // A manage op is served by the node, and the node starts a stopped herdr
                            // for one (#324, #325), so a machine that answers is one to create on.
                            SheetCard(
                                icon = null,
                                iconTint = null,
                                title = machine.name,
                                subtitle = when {
                                    !machine.isReachable -> machine.trouble ?: "Unreachable"
                                    machine.id == node.id -> "What this sheet is aimed at"
                                    machine.kind == "local" -> "The node this device is connected to"
                                    else -> "A paired machine"
                                },
                                selected = machine.id == node.id,
                                compact = breakpoint == Breakpoint.Landscape,
                                onClick = if (!machine.isReachable) {
                                    null
                                } else {
                                    (
                                        {
                                            onNode(machine.id)
                                            step = Step.Menu
                                            refusal = null
                                        }
                                        )
                                },
                                label = if (machine.isReachable) "Create on ${machine.name}" else null,
                            )
                        }
                        SheetCard(
                            icon = null,
                            iconTint = null,
                            title = "Pair a machine",
                            subtitle = "Add another node to this herd",
                            compact = breakpoint == Breakpoint.Landscape,
                            onClick = onNodePicker,
                        )
                        // A peer answers `caps` to its own clients, not to this one, so the agent
                        // kinds and named sessions belong to the node this device is connected to.
                        // Everything else in the sheet is addressed by id and reaches any of them.
                        if (nodes.any { it.herdrOn }) {
                            Note("Herdr's agents and named sessions are offered by the node this device is connected to; everything else can be made on any machine here.")
                        }
                    }

                    Step.Workspace -> Fields {
                        LabelledField("Label", "kampr", label) { label = it }
                        LabelledField("Directory", "/home/dbrain/dev/kampr", cwd) { cwd = it }
                        if (viaHerdr) {
                            EnvEditor(
                                env,
                                { index, row -> env[index] = row },
                                { env.add("" to "") },
                                { env.removeAt(it) },
                            )
                            Note("A workspace, its directory and its variables in one call — a Claude session in this worktree with these variables is one action, not a script.")
                        } else {
                            LabelledField("Command", "the login shell", workspaceCommand) { workspaceCommand = it }
                            Note("A named group of Kampr sessions on ${node.name}, starting with one in this directory. Its tabs and splits are kept by Kampr.")
                        }
                    }

                    Step.Tab -> Fields {
                        LabelledField("Label", "tests", label) { label = it }
                        LabelledField("Directory", pane?.cwd ?: "/home/dbrain/dev/kampr", cwd) { cwd = it }
                        Note(
                            if (workspaceId == null) {
                                "Open a pane in a workspace first — a tab is created inside one."
                            } else {
                                "In ${pane.workspace ?: workspaceId}."
                            },
                        )
                    }

                    Step.Worktree -> Fields {
                        Segmented(
                            listOf("New branch", "Existing path"),
                            if (existingWorktree) 1 else 0,
                            { existingWorktree = it == 1 },
                            Modifier.fillMaxWidth(),
                        )
                        if (existingWorktree) {
                            if (lists) {
                                LabelledField("Repository", pane?.cwd ?: "/home/dbrain/dev/kampr", cwd) { cwd = it }
                                WorktreeRows(
                                    worktrees,
                                    asked = resumeIn != null,
                                    onOpen = { tree ->
                                        when (val open = tree.open) {
                                            null -> run(ManageOp.WorktreeOpen(nodeId, tree.path, trimmedCwd, trimmedLabel, provider))

                                            else -> {
                                                onCreated(open)
                                                onDismiss()
                                            }
                                        }
                                    },
                                    removable = ManageOp.WorktreeRemove.OP in node.ops,
                                )
                            }
                            LabelledField("Path", "/home/dbrain/dev/kampr-feat-x", worktreePath) { worktreePath = it }
                        } else {
                            LabelledField("Branch", "feat/mesh-auth", branch) { branch = it }
                            LabelledField("Base", "main", base) { base = it }
                            LabelledField("Repository", pane?.cwd ?: "/home/dbrain/dev/kampr", cwd) { cwd = it }
                        }
                        if (!ownWorkspace) LabelledField("Label", "mesh-auth", label) { label = it }
                        Note(
                            when {
                                viaHerdr -> "Herdr's own git support: a worktree for the branch, and a workspace opened on it."
                                ownWorkspace -> "A git worktree for the branch, and a Kampr workspace named after it with a session in it."
                                else -> "A git worktree for the branch, and a Kampr session in it."
                            },
                        )
                    }

                    Step.Native -> NativeSessionFields(
                        command = nativeCommand,
                        onCommand = { nativeCommand = it },
                        cwd = cwd,
                        onCwd = { cwd = it },
                        label = label,
                        onLabel = { label = it },
                        desk = nativeDesk.takeIf { node.hasDesk },
                        onDesk = { nativeDesk = it },
                        beside = pane?.takeUnless { it.isNative }?.let(::paneTitle),
                    )

                    Step.Claude -> ClaudeFields(
                        cwd = cwd,
                        onCwd = { cwd = it },
                        prompt = claudePrompt,
                        onPrompt = { claudePrompt = it },
                        stored = stored,
                        refusal = resumableRefusal,
                        nodeName = node.name,
                        onResume = { run(ManageOp.ClaudeResume(nodeId, it)) },
                    )

                    Step.Muffit -> Fields {
                        LabelledField("Directory", "/home/dbrain/dev/kampr", cwd) { cwd = it }
                        LabelledField("First prompt", "tidy the parser", muffitPrompt) { muffitPrompt = it }
                        Toggle(
                            muffitTerminal,
                            "In a terminal",
                            "Muffit's own TUI in a Kampr session, its conversation beside it",
                        ) { muffitTerminal = it }
                        Note(
                            if (muffitTerminal) {
                                "A muffit agent on ${node.name}, in a terminal as if you had typed muffit there."
                            } else {
                                "A muffit agent on ${node.name} in the background. It has no terminal: it is a conversation, and its questions arrive here to be answered."
                            },
                        )
                    }

                    Step.Session -> Fields {
                        LabelledField("Name", "agents", sessionName) { sessionName = it }
                        if (sessionName.text.isNotEmpty() && !SESSION_NAME.matches(sessionName.text.trim())) {
                            Note("Letters, digits, - and _ only, up to 64 — the name becomes a directory and a command line.")
                        }
                        SessionList(caps?.sessions.orEmpty()) { run(ManageOp.SessionStop(nodeId, it)) }
                        Note("A named session is its own Herdr server with its own socket, so the node starts it by running the CLI rather than calling a method. It joins the herd as another node.")
                    }
                }
                Box(Modifier.height(6.dp))
            }
        }

        Column(
            Modifier.padding(start = 20.dp, end = 20.dp, top = 10.dp),
            verticalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            if (step == Step.Menu && pick == Pick.Split) {
                val note = "A split changes the Herdr layout, so the desk and every other viewer get the new shape too." +
                    if (onSplit != null) " Both halves open together in the mosaic." else ""
                KText(note, tokens.type.captionSmall, tokens.color.working, Modifier.announce(note), maxLines = 3)
            }
            // A "Start claude" that cannot be pressed, with the reason a scroll away in the card
            // above it, is what the operator read as a broken button. The reason belongs beside
            // the button that is refusing.
            if (step == Step.Menu && pick == Pick.Agent && agentTarget == null) {
                val why = if (ownPanes.isEmpty()) {
                    "There is no pane on ${node.name} to start ${kind ?: "an agent"} in — make a workspace first."
                } else {
                    "Pick the pane ${kind ?: "the agent"} starts in."
                }
                KText(
                    why,
                    tokens.type.captionSmall,
                    tokens.color.working,
                    Modifier.announce(why),
                    maxLines = 3,
                )
            }
            refusal?.let {
                KText(it, tokens.type.captionSmall, tokens.color.blocked, Modifier.announce(it, urgent = true), maxLines = 3)
            }
        }
        if (step != Step.Node) {
            SheetActions(
                confirm = if (inFlight != null) "Waiting for the node" else action.first,
                onConfirm = { action.second?.invoke() },
                onCancel = onDismiss,
                enabled = inFlight == null && action.second != null,
            )
        } else {
            Box(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun Fields(content: @Composable () -> Unit) {
    Column(
        Modifier.padding(horizontal = 20.dp),
        verticalArrangement = Arrangement.spacedBy(11.dp),
    ) { content() }
}

@Composable
private fun Note(text: String) {
    val tokens = Kampr.tokens
    KText(text, tokens.type.captionSmall, tokens.color.mute, maxLines = 4)
}

@Composable
private fun Menu(
    breakpoint: Breakpoint,
    herdrSide: Boolean,
    onSide: (Boolean) -> Unit,
    nodes: List<NodeInfo>,
    node: NodeInfo,
    pane: PaneInfo?,
    peers: List<NodeInfo>,
    kinds: List<String>,
    allKinds: Boolean,
    kind: String?,
    pick: Pick,
    direction: SplitDirection,
    ratio: Double,
    sessions: List<SessionInfo>,
    muffit: Boolean,
    kamprKinds: List<String>,
    kamprPane: PaneInfo?,
    onStep: (Step, herdr: Boolean) -> Unit,
    onPick: (Pick) -> Unit,
    onDirection: (SplitDirection) -> Unit,
    onRatio: (Double) -> Unit,
    onKind: (String) -> Unit,
    onKamprKind: (String) -> Unit,
    kamprLaunch: String?,
    agentBeside: Boolean,
    onAgentBeside: (Boolean) -> Unit,
    onMoreKinds: () -> Unit,
    agentPanes: List<PaneInfo>,
    agentTarget: PaneInfo?,
    agentPane: String?,
    onAgentPane: (String) -> Unit,
    agentName: TextFieldValue,
    onAgentName: (TextFieldValue) -> Unit,
    agentFlags: TextFieldValue,
    onAgentFlags: (TextFieldValue) -> Unit,
    keepFlags: Boolean,
    onKeepFlags: (Boolean) -> Unit,
) {
    val compact = breakpoint == Breakpoint.Landscape
    val agent = AgentPick(
        kinds, allKinds, kind, agentName, onAgentName, agentFlags, onAgentFlags, keepFlags,
        onKeepFlags, onKind, onMoreKinds, node.name, agentPanes, agentTarget, agentPane, onAgentPane,
    )
    val extras = Extras(pane, pick, direction, ratio, sessions, { onStep(it, true) }, onPick, onDirection, onRatio)
    val kampr = KamprPick(node, pick, muffit, kamprKinds, kind, kamprPane, kamprLaunch, agentBeside, onAgentBeside, onStep, onPick, onKamprKind)
    val tokens = Kampr.tokens
    Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
        // First, because it governs everything under it: everything this sheet makes is made on
        // one machine, and the herd's own New button has to aim somewhere before you have a pane
        // to aim it from. Buried at the bottom it read as "it always uses the first server".
        SheetCard(
            icon = KamprIcons.nodes,
            iconTint = tokens.color.dim,
            title = node.name,
            subtitle = if (peers.isEmpty()) {
                "The only machine in this herd"
            } else {
                "Made here — tap for the other ${peers.size}"
            },
            compact = true,
            onClick = { onStep(Step.Node, false) },
            label = "Change machine, currently ${node.name}",
        )
        if (node.herdrOn) {
            Segmented(
                listOf("Kampr", "Herdr"),
                if (herdrSide) 1 else 0,
                { onSide(it == 1) },
                Modifier.fillMaxWidth(),
                what = "options",
            )
        }
    }
    Box(Modifier.height(9.dp))
    if (herdrSide && node.herdrOn) HerdrCards(compact, extras, agent) else KamprCards(compact, kampr)
}

// Eleven parameters about one card, threaded through two layouts, was the alternative.
private class AgentPick(
    val kinds: List<String>,
    val allKinds: Boolean,
    val kind: String?,
    val name: TextFieldValue,
    val onName: (TextFieldValue) -> Unit,
    val flags: TextFieldValue,
    val onFlags: (TextFieldValue) -> Unit,
    val keep: Boolean,
    val onKeep: (Boolean) -> Unit,
    val onKind: (String) -> Unit,
    val onMoreKinds: () -> Unit,
    val nodeName: String,
    val panes: List<PaneInfo>,
    val target: PaneInfo?,
    val paneId: String?,
    val onPane: (String) -> Unit,
)

// What the Kampr half of the menu reads and writes, for the same reason `Extras` exists.
private class KamprPick(
    val node: NodeInfo,
    val pick: Pick,
    val muffit: Boolean,
    val kinds: List<String>,
    val kind: String?,
    val pane: PaneInfo?,
    val launch: String?,
    val beside: Boolean,
    val onBeside: (Boolean) -> Unit,
    val onStep: (Step, Boolean) -> Unit,
    val onPick: (Pick) -> Unit,
    val onKind: (String) -> Unit,
)

@Composable
private fun KamprCards(compact: Boolean, kampr: KamprPick) {
    val tokens = Kampr.tokens
    val node = kampr.node
    val pick = kampr.pick
    val muffit = kampr.muffit
    val onStep: (Step) -> Unit = { kampr.onStep(it, false) }
    val onPick = kampr.onPick
    val native = node.native == true
    Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
        SheetCard(
            icon = KamprIcons.workspace,
            iconTint = tokens.color.accent,
            title = "Kampr session",
            subtitle = if (node.native == true) {
                "A shell or a command, kept running by Kampr"
            } else {
                "Needs Kampr 0.1.119 on ${node.name}"
            },
            compact = compact,
            selected = pick == Pick.Native,
            onClick = if (node.native == true) {
                (
                    {
                        onPick(Pick.Native)
                        onStep(Step.Native)
                    }
                    )
            } else {
                null
            },
        )
        if (muffit) {
            SheetCard(
                icon = KamprIcons.muffit,
                iconTint = tokens.color.dim,
                title = "Muffit session",
                subtitle = "An agent that is a conversation, not a terminal",
                compact = compact,
                onClick = { onStep(Step.Muffit) },
            )
        }
        if (node.claude == true) {
            SheetCard(
                icon = KamprIcons.chat,
                iconTint = tokens.color.dim,
                title = CLAUDE_CARD,
                subtitle = "A conversation with Claude, with no terminal behind it",
                compact = compact,
                onClick = { onStep(Step.Claude) },
            )
        }
        SheetCard(
            icon = KamprIcons.workspace,
            iconTint = tokens.color.dim,
            title = "Kampr workspace",
            subtitle = "A named group of sessions, with its own tabs",
            compact = compact,
            onClick = if (native) ({ onStep(Step.Workspace) }) else null,
        )
        SheetCard(
            icon = KamprIcons.tab,
            iconTint = tokens.color.dim,
            title = "Kampr tab",
            subtitle = kampr.pane?.workspace?.let { "Another tab in $it" } ?: "Open a Kampr session in a workspace first",
            compact = compact,
            onClick = if (native && kampr.pane?.workspaceKey != null) ({ onStep(Step.Tab) }) else null,
        )
        SheetCard(
            icon = KamprIcons.branch,
            iconTint = tokens.color.dim,
            title = "Kampr worktree",
            subtitle = "A branch in its own directory, and a session in it",
            compact = compact,
            onClick = if (native) ({ onStep(Step.Worktree) }) else null,
        )
    }
    if (kampr.kinds.isNotEmpty()) {
        SheetSection("Start an agent", compact)
        Box(Modifier.padding(horizontal = 20.dp)) {
            Surface(Modifier.fillMaxWidth()) {
                Column(
                    Modifier.padding(horizontal = 15.dp, vertical = 13.dp),
                    verticalArrangement = Arrangement.spacedBy(11.dp),
                ) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        kampr.kinds.forEach { k ->
                            Chip(k, k == kampr.kind && pick == Pick.KamprAgent, { kampr.onKind(k) }, label = "Start $k as a Kampr session")
                        }
                    }
                    kampr.launch?.let { line ->
                        KText(
                            listOfNotNull(line, kampr.pane?.cwd).joinToString(" · "),
                            tokens.type.meta,
                            tokens.color.dim,
                            Modifier.named("Starts $line"),
                            maxLines = 2,
                        )
                        kampr.pane?.let { pane ->
                            Toggle(kampr.beside, "Beside ${paneTitle(pane)}", "Split from it, rather than on its own", kampr.onBeside)
                        }
                    }
                }
            }
        }
    }
}

// What the herdr half of the menu reads and writes, gathered so it can be handed whole to whichever
// column it is drawn in.
private class Extras(
    val pane: PaneInfo?,
    val pick: Pick,
    val direction: SplitDirection,
    val ratio: Double,
    val sessions: List<SessionInfo>,
    val onStep: (Step) -> Unit,
    val onPick: (Pick) -> Unit,
    val onDirection: (SplitDirection) -> Unit,
    val onRatio: (Double) -> Unit,
)

@Composable
private fun HerdrCards(compact: Boolean, extras: Extras, agent: AgentPick) {
    val tokens = Kampr.tokens
    val pane = extras.pane
    val pick = extras.pick
    Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
        SheetCard(
            icon = KamprIcons.workspace,
            iconTint = tokens.color.dim,
            title = "Workspace",
            subtitle = "A herdr workspace: a directory and a fresh shell",
            compact = compact,
            selected = pick == Pick.Workspace,
            onClick = {
                extras.onPick(Pick.Workspace)
                extras.onStep(Step.Workspace)
            },
        )
        SheetCard(
            icon = KamprIcons.tab,
            iconTint = tokens.color.dim,
            title = "Tab",
            subtitle = pane?.takeUnless { it.isNative }?.workspace?.let { "Another tab in $it" } ?: "Open a herdr pane first",
            compact = compact,
            onClick = if (pane == null || pane.isNative) null else ({ extras.onStep(Step.Tab) }),
        )
        SheetCard(
            icon = KamprIcons.split,
            iconTint = tokens.color.dim,
            title = "Split this pane",
            subtitle = if (pane == null) "Open a pane first" else "Changes the layout at the desk too",
            compact = compact,
            selected = pick == Pick.Split,
            trailing = if (pane == null) {
                ({})
            } else {
                (
                    {
                        Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                            Chip(
                                "Right",
                                extras.direction == SplitDirection.Right,
                                { extras.onDirection(SplitDirection.Right) },
                                quiet = true,
                                label = "Split to the right",
                            )
                            Chip(
                                "Down",
                                extras.direction == SplitDirection.Down,
                                { extras.onDirection(SplitDirection.Down) },
                                quiet = true,
                                label = "Split downwards",
                            )
                        }
                    }
                    )
            },
        )
        if (pane != null && pick == Pick.Split) {
            Row(
                Modifier.padding(start = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                LabelText("Ratio", tokens.type.micro, tokens.color.mute, Modifier.padding(top = 8.dp))
                RATIOS.forEach { (text, value) ->
                    Chip(text, extras.ratio == value, { extras.onRatio(value) }, quiet = true, label = "Split ratio $text")
                }
            }
        }
    }

    SheetSection("Start an agent", compact)
    Box(Modifier.padding(horizontal = 20.dp)) {
        Surface(Modifier.fillMaxWidth()) {
            Column(
                Modifier.padding(horizontal = 15.dp, vertical = 13.dp),
                verticalArrangement = Arrangement.spacedBy(11.dp),
            ) {
                if (agent.kinds.isEmpty()) {
                    KText("The node has offered no agent kinds.", tokens.type.captionSmall, tokens.color.mute)
                } else {
                    val shown = if (agent.allKinds) agent.kinds else agent.kinds.take(AGENT_CHIPS)
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        shown.forEach { k ->
                            Chip(k, k == agent.kind && pick == Pick.Agent, { agent.onKind(k) }, label = "Start a $k agent")
                        }
                        val rest = agent.kinds.size - shown.size
                        if (rest > 0) {
                            Chip("+$rest more", false, agent.onMoreKinds, quiet = true, label = "Show $rest more agent kinds")
                        }
                    }
                }
                if (pane == null && pick == Pick.Agent && agent.panes.isNotEmpty()) {
                    PanePick(agent)
                }
                val chosen = agent.kind
                if (agent.target != null && pick == Pick.Agent && chosen != null) {
                    KField("Name it, or take the harness's own", agent.name, onChange = agent.onName)
                    AgentLaunch(chosen, agent)
                }
                KText(
                    when {
                        agent.target != null ->
                            "Offered by the node, not baked into the app — whatever Herdr can detect on that machine."

                        agent.panes.isEmpty() ->
                            "There is no pane on ${agent.nodeName} to start one in — make a workspace first."

                        else -> "An agent starts inside a pane. Pick the one on ${agent.nodeName} it runs in."
                    },
                    tokens.type.captionSmall,
                    tokens.color.mute,
                    maxLines = 3,
                )
            }
        }
    }

    SheetSection("From a branch", compact)
    Box(Modifier.padding(horizontal = 20.dp)) {
        SheetCard(
            icon = KamprIcons.branch,
            iconTint = tokens.color.dim,
            title = "Worktree",
            subtitle = "A branch, its own directory, its own workspace",
            compact = compact,
            onClick = { extras.onStep(Step.Worktree) },
        )
    }

    SheetSection("Another herdr server", compact)
    Box(Modifier.padding(horizontal = 20.dp)) {
        SheetCard(
            icon = null,
            iconTint = null,
            title = "Named session",
            subtitle = extras.sessions.takeIf { it.isNotEmpty() }
                ?.joinToString(", ") { it.name }
                ?.let { "Its own server · $it" }
                ?: "Its own server",
            subtitleMono = extras.sessions.isNotEmpty(),
            compact = compact,
            onClick = { extras.onStep(Step.Session) },
        )
    }
}

// The panes of the machine this sheet is aimed at, because `agent.start` takes a pane and the
// herd's + has none to give it. Titled the way the herd titles them, harness and all, so the pane
// already running a `claude` is recognisable as that before it is picked.
@Composable
private fun PanePick(agent: AgentPick) {
    val tokens = Kampr.tokens
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        LabelText("In which pane", tokens.type.micro, tokens.color.mute)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            agent.panes.forEach { p ->
                val title = paneTitle(p)
                Chip(title, p.id == agent.paneId, { agent.onPane(p.id) }, label = "Start it in $title")
            }
        }
    }
}

// The launch, printed. A flag kept per harness is invisible by the second time it is used unless
// something says what is about to run — and one of these flags removes the confirmation an agent
// would otherwise ask for, which is not a thing to leave to memory.
@Composable
private fun AgentLaunch(kind: String, agent: AgentPick) {
    val tokens = Kampr.tokens
    val argv = parseArgs(agent.flags.text)
    val line = commandLine(kind, argv)
    val risky = argv.filter(::bypassesSafety)
    KField(
        "--flags for $kind",
        agent.flags,
        label = "Arguments for $kind",
        onChange = agent.onFlags,
    )
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        KText(
            line,
            tokens.type.meta,
            if (risky.isEmpty()) tokens.color.text else tokens.color.blocked,
            Modifier.weight(1f).named("Starts $line"),
            maxLines = 3,
        )
        Chip(
            "Remember",
            agent.keep,
            { agent.onKeep(!agent.keep) },
            quiet = true,
            label = "Remember these arguments for $kind",
        )
    }
    if (risky.isNotEmpty()) {
        val warning = risky.joinToString(" ") +
            " removes a confirmation step — this agent will act without asking"
        Row(
            Modifier
                .fillMaxWidth()
                .background(tokens.color.blockedBg, RoundedCornerShape(tokens.radii.sm))
                .announce(warning)
                .padding(horizontal = 10.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            IconGlyph(KamprIcons.warning, 13.dp, tokens.color.blocked)
            KText(warning, tokens.type.captionSmall, tokens.color.dim, maxLines = 3)
        }
    }
}

@Composable
private fun SessionList(sessions: List<SessionInfo>, onStop: (String) -> Unit) {
    val tokens = Kampr.tokens
    if (sessions.isEmpty()) return
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        LabelText("On this host", tokens.type.micro, tokens.color.mute)
        sessions.forEach { session ->
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Mark(
                    if (session.running) tokens.color.done else tokens.color.idle,
                    if (session.running) MarkShape.Bar else MarkShape.Ring,
                    6.dp,
                )
                KText(
                    session.name,
                    tokens.type.meta,
                    if (session.served) tokens.color.text else tokens.color.mute,
                    Modifier.weight(1f).named(
                        "${session.name}, ${if (session.running) "running" else "stopped"}" +
                            if (session.served) "" else ", not served by this node",
                    ),
                )
                // An operator may restrict the set this node serves, and a session outside it
                // never joins the herd however healthy it looks here — so it is named as
                // somewhere no pane of this client's will ever open.
                if (!session.served) {
                    KText("Not served", tokens.type.metaSmall, tokens.color.mute)
                }
                if (session.running) {
                    PrimaryAction(
                        "Stop",
                        { onStop(session.name) },
                        Modifier.defaultMinSize(minWidth = 64.dp),
                        tokens.type.buttonSmall,
                        6.dp,
                        label = "Stop the ${session.name} session",
                        danger = true,
                    )
                }
            }
        }
    }
}
