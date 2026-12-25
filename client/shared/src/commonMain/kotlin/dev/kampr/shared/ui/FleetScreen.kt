package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.Cohort
import dev.kampr.shared.model.Herd
import dev.kampr.shared.model.Matching
import dev.kampr.shared.model.cohorts
import dev.kampr.shared.model.fleetTargets
import dev.kampr.shared.model.matching
import dev.kampr.shared.model.orderedNodes
import dev.kampr.shared.model.recipients
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.Palette
import dev.kampr.shared.wire.FleetCommand
import dev.kampr.shared.wire.FleetInfo
import dev.kampr.shared.wire.ManageOp
import dev.kampr.shared.wire.PaneInfo
import dev.kampr.shared.wire.Question
import dev.kampr.shared.wire.ServerMsg

// The fleet board: every run, grouped by the fan-out that produced it, with what needs somebody at
// the top.
//
// It answers two questions and is laid out in that order — *which host needs me*, then *how did
// they all go*. A waiting host shows its question inline with the choices the prompt declared for
// itself, so the commonest reply is one tap without opening anything.
@Composable
fun FleetScreen(
    herd: Herd,
    breakpoint: Breakpoint,
    onOpenPane: (String) -> Unit,
    onAnswer: (paneId: String, text: String) -> Unit,
    onStop: (paneId: String) -> Unit,
    onRun: (command: String) -> Unit,
    canRun: Boolean,
    // The node's memory of what has been run here, and the two ops that curate it. It arrives
    // unasked on the greeting and again after every change, so this screen never asks for it.
    book: ServerMsg.FleetBook = ServerMsg.FleetBook(),
    onBook: (ManageOp) -> Unit = {},
    onForget: (paneId: String) -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    val cohorts = herd.cohorts()
    val targets = fleetTargets(herd.orderedNodes())
    var confirming by remember { mutableStateOf<PendingBroadcast?>(null) }
    var composing by remember { mutableStateOf(false) }
    // What the box opens holding, when a quick link on the empty board opened it. Cleared by the
    // **Run** chip, which is the operator asking for an empty box.
    var staged by remember { mutableStateOf<FleetCommand?>(null) }

    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        PageBar("Fleet") {
            val finished = cohorts.flatMap { it.finishedPanes }
            val clears = canRun && finished.isNotEmpty()
            val runs = canRun && targets.isNotEmpty()
            if (clears || runs) {
                Joined(Modifier.padding(vertical = 3.dp).padding(end = 8.dp), tokens.radii.sm) {
                    if (clears) FleetChip("Clear", isDefault = false, said = "Clear every finished run") { finished.forEach(onForget) }
                    if (runs) {
                        FleetChip("Run", isDefault = true) {
                            staged = null
                            composing = true
                        }
                    }
                }
            }
        }
        if (cohorts.isEmpty()) {
            EmptyBoard(
                hosts = targets.size,
                canRun = canRun,
                quick = if (canRun) quickRuns(book) else emptyList(),
                onStage = {
                    staged = it
                    composing = true
                },
                onRun = onRun,
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = LocalSafeArea.current.bottom + 12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                items(cohorts, key = { it.id }) { cohort ->
                    CohortBlock(cohort, herd, onOpenPane, onAnswer, onStop, onForget.takeIf { canRun }) { confirming = it }
                }
            }
        }
    }

    if (composing) {
        RunSheet(
            hosts = targets.size,
            book = book,
            staged = staged,
            breakpoint = breakpoint,
            onCancel = { composing = false },
            onRun = {
                onRun(it)
                composing = false
            },
            onBook = onBook,
        )
    }

    confirming?.let { pending ->
        BroadcastConfirm(
            pending = pending,
            breakpoint = breakpoint,
            onCancel = { confirming = null },
            onConfirm = {
                pending.recipients.forEach { onAnswer(it, pending.answer) }
                confirming = null
            },
        )
    }
}

// One answer, about to reach more than one machine. Held until the operator has seen exactly which.
private data class PendingBroadcast(
    val answer: String,
    val label: String,
    val prompt: String,
    val recipients: List<String>,
    val hostNames: List<String>,
    val differingNames: List<String>,
)

// What the node remembers, ready to put in the box: everything kept, then whatever else has been
// run recently, deduplicated on the line itself so a command that is both does not appear twice.
//
// Capped, because this is the *empty* board and a wall of history is not a calmer screen than the
// sentence it replaced. Kept commands are the curated half and come first; recent ones fill what
// is left.
internal const val QUICK_RUNS = 6

internal fun quickRuns(book: ServerMsg.FleetBook): List<FleetCommand> {
    val seen = mutableSetOf<String>()
    return (book.saved + book.recent)
        .filter { it.command.isNotBlank() && seen.add(it.command) }
        .take(QUICK_RUNS)
}

@Composable
private fun EmptyBoard(
    hosts: Int,
    canRun: Boolean,
    quick: List<FleetCommand>,
    onStage: (FleetCommand) -> Unit,
    onRun: (String) -> Unit,
) {
    val tokens = Kampr.tokens
    Column(
        modifier = Modifier.fillMaxSize().padding(vertical = 32.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        KText("No fleet runs", tokens.type.paneTitle, tokens.color.text)
        KText(
            when {
                !canRun -> "This device can watch fleet runs but not start them."
                hosts == 0 -> "No machine in this herd can be reached right now."
                else -> "One command, on all $hosts machines you can reach."
            },
            tokens.type.caption,
            tokens.color.mute,
            Modifier.padding(horizontal = PAGE_EDGE),
            maxLines = 2,
        )
        // **The board with nothing on it is the only screen with room to spare**, and the operator
        // arriving at it has come to start something. Reaching what the node already remembers
        // used to be Run, then the entry, then Run; from here it is the entry, then Run.
        //
        // A quick link has the two presses the sheet's own rows have: the card stages the line, and
        // **Run** fans it out from here — one press, named with the line and with how many machines
        // it reaches. `RunSheet` is where that rule is written down.
        if (quick.isNotEmpty()) {
            Column(
                modifier = Modifier.padding(top = 12.dp).widthIn(max = PAGE_MAX).fillMaxWidth(),
            ) {
                Rule()
                quick.forEach { QuickRun(it, hosts, onStage, onRun) }
            }
        }
    }
}

@Composable
private fun QuickRun(
    command: FleetCommand,
    hosts: Int,
    onStage: (FleetCommand) -> Unit,
    onRun: (String) -> Unit,
) {
    val tokens = Kampr.tokens
    Row(
        modifier = Modifier.fillMaxWidth().ruled().padding(horizontal = PAGE_EDGE, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(
            modifier = Modifier
                .weight(1f)
                .action("Put ${command.command} in the run box", { onStage(command) }),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            // The label never replaces the command, on this screen for the same reason it does not
            // in the sheet: what is about to run on every machine in the herd has to be readable.
            command.label?.let { KText(it, tokens.type.bodyStrong, tokens.color.text, maxLines = 1) }
            KText(command.command, tokens.type.captionSmall, tokens.color.accent, maxLines = 2)
        }
        RunNow(command, hosts) { onRun(command.command) }
    }
}

@Composable
private fun CohortBlock(
    cohort: Cohort,
    herd: Herd,
    onOpenPane: (String) -> Unit,
    onAnswer: (String, String) -> Unit,
    onStop: (String) -> Unit,
    onForget: ((String) -> Unit)?,
    onBroadcast: (PendingBroadcast) -> Unit,
) {
    val tokens = Kampr.tokens
    Column(Modifier.widthIn(max = PAGE_MAX).fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth().ruled().padding(start = PAGE_EDGE, top = 16.dp, end = 12.dp, bottom = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                KText(cohort.command, tokens.type.cardTitle, tokens.color.accent, Modifier.asHeading(), maxLines = 2)
                Tally(cohort)
            }
            if (onForget != null && cohort.finished) {
                QuietAction("Clear", { cohort.finishedPanes.forEach(onForget) }, label = "Clear ${cohort.command}")
            }
        }
        cohort.panes.forEach { pane ->
            HostRow(pane, herd, onOpenPane, onAnswer, onStop, onBroadcast)
        }
    }
}

@Composable
private fun Tally(cohort: Cohort) {
    val tokens = Kampr.tokens
    // Order matters: what needs somebody reads first, and a success is the last thing anybody
    // needs to be told about.
    val parts = listOf(
        cohort.waiting to ("need you" to (tokens.color.blocked to MarkShape.Bar)),
        cohort.running to ("running" to (tokens.color.working to MarkShape.Half)),
        cohort.quiet to ("quiet" to (tokens.color.idle to MarkShape.Ring)),
        cohort.failed to ("failed" to (tokens.color.blocked to MarkShape.Square)),
        cohort.succeeded to ("done" to (tokens.color.done to MarkShape.Circle)),
    ).filter { it.first > 0 }
    Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        parts.forEach { (count, said) ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Mark(said.second.first, said.second.second, 7.dp)
                KText("$count ${said.first}", tokens.type.caption, tokens.color.dim)
            }
        }
    }
}

@Composable
private fun HostRow(
    pane: PaneInfo,
    herd: Herd,
    onOpenPane: (String) -> Unit,
    onAnswer: (String, String) -> Unit,
    onStop: (String) -> Unit,
    onBroadcast: (PendingBroadcast) -> Unit,
) {
    val tokens = Kampr.tokens
    val fleet = pane.fleet ?: return
    val host = herd.nodes.firstOrNull { it.id == pane.nodeId }?.name ?: pane.nodeId
    val said = fleetWord(fleet, tokens.color)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .ruled()
            .action("$host, ${said.first}. Open this run", { onOpenPane(pane.id) })
            .padding(start = PAGE_EDGE, top = 7.dp, end = 12.dp, bottom = 7.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(Modifier.touchable(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            Mark(said.second, fleetShape(fleet), 8.dp)
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
                KText(host, tokens.type.bodyStrong, tokens.color.text, Modifier.weight(1f, fill = false))
                KText(said.first, tokens.type.caption, tokens.color.dim)
            }
            if (!fleet.isFinished) QuietAction("Stop", { onStop(pane.id) }, label = "Stop this run on $host")
        }
        // The node cannot read this run at all, and a board that stayed silent would let a host
        // that is waiting look merely idle (probe #332).
        if (fleet.blind) {
            KText(
                "state unreadable — this command changes user",
                tokens.type.captionSmall,
                tokens.color.mute,
                maxLines = 2,
            )
        }
        fleet.question?.let { question ->
            QuestionBlock(pane, herd, question, onAnswer, onOpenPane, onBroadcast)
        }
    }
}

@Composable
private fun QuestionBlock(
    pane: PaneInfo,
    herd: Herd,
    question: Question,
    onAnswer: (String, String) -> Unit,
    onOpenPane: (String) -> Unit,
    onBroadcast: (PendingBroadcast) -> Unit,
) {
    val tokens = Kampr.tokens
    val said = when {
        question.isSecret -> "Asking for a password"
        question.ownsTheScreen -> "This one has taken the whole screen"
        question.prompt.isBlank() -> "Waiting, having said nothing"
        else -> question.prompt
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        KText(said, tokens.type.body, tokens.color.text, maxLines = 3)
        // Weaker evidence, and it says so rather than passing for a measurement (probe #341).
        if (question.inferred) {
            KText("looks like it is asking", tokens.type.captionSmall, tokens.color.mute)
        }
        // Every rung that is not two buttons ends in the same place: open the pane and type. The
        // fallback is always available, which is why no pattern here is load-bearing.
        if (question.answerable.isEmpty()) {
            KText(
                "Open to answer",
                tokens.type.caption,
                tokens.color.accent,
                Modifier.action("Open this run to answer it", { onOpenPane(pane.id) }),
            )
            return@Column
        }
        val match = herd.matching(pane.id).getOrNull()
        val broadcasts = match != null && match.reach > 1
        // A fleet answer is `input`, which is `typing`, which is dropped over a socket that is not
        // live — the pane's own chips and these are the same defect. `undelivered` is nothing here
        // because a board pane is not watched, so nothing counts a lost press against it: what
        // bites on this screen is the socket, and that is what is read.
        val reach = answering(LocalConnectionStatus.current, 0)
        Joined(radius = tokens.radii.sm) {
            question.answerable.forEach { option ->
                FleetChip(option.label, option.key == question.defaultKey, enabled = reach.enabled) {
                    if (broadcasts) {
                        onBroadcast(pendingFor(match, herd, option.key, option.label, question.prompt))
                    } else {
                        onAnswer(pane.id, option.key)
                    }
                }
            }
        }
        reach.note?.let { KText(it, tokens.type.captionSmall, tokens.color.blocked, maxLines = 2) }
        if (broadcasts) {
            val n = match.others.size
            KText(
                "$n other host${if (n == 1) "" else "s"} asking the same thing",
                tokens.type.captionSmall,
                tokens.color.mute,
            )
        }
    }
}

private fun pendingFor(
    match: Matching,
    herd: Herd,
    key: String,
    label: String,
    prompt: String,
): PendingBroadcast {
    fun name(id: String): String {
        val nodeId = herd.panes.firstOrNull { it.id == id }?.nodeId ?: return id
        return herd.nodes.firstOrNull { it.id == nodeId }?.name ?: nodeId
    }
    return PendingBroadcast(
        answer = key,
        label = label,
        prompt = prompt,
        recipients = match.recipients(),
        hostNames = match.recipients().map(::name),
        differingNames = match.differing.map { name(it.id) },
    )
}

// One tap, several root shells. The hosts it will reach are named, and so are the ones it will
// not — the silent third of a fleet is what bites you.
@Composable
private fun BroadcastConfirm(
    pending: PendingBroadcast,
    breakpoint: Breakpoint,
    onCancel: () -> Unit,
    onConfirm: () -> Unit,
) {
    val tokens = Kampr.tokens
    val n = pending.recipients.size
    BottomSheet(breakpoint, onCancel) {
        SheetHeader(
            title = "Answer $n host${if (n == 1) "" else "s"}",
            subtitle = null,
            onBack = null,
            onClose = onCancel,
            compact = breakpoint == Breakpoint.Landscape,
        )
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            KText(pending.prompt, tokens.type.body, tokens.color.mute, maxLines = 3)
            KText(
                "Sending \"${pending.label}\" to ${pending.hostNames.joinToString(", ")}.",
                tokens.type.body,
                tokens.color.text,
                maxLines = 4,
            )
            if (pending.differingNames.isNotEmpty()) {
                KText(
                    "Not sending to ${pending.differingNames.joinToString(", ")} — asking something else.",
                    tokens.type.caption,
                    tokens.color.working,
                    maxLines = 3,
                )
            }
        }
        val reach = answering(LocalConnectionStatus.current, 0)
        reach.note?.let {
            KText(it, tokens.type.caption, tokens.color.blocked, Modifier.padding(start = 20.dp, top = 12.dp, end = 20.dp), maxLines = 2)
        }
        SheetActions(
            confirm = "Send to $n host${if (n == 1) "" else "s"}",
            onConfirm = onConfirm,
            onCancel = onCancel,
            enabled = reach.enabled,
            confirmLabel = "Send \"${pending.label}\" to $n host${if (n == 1) "" else "s"}",
        )
    }
}

private fun fleetShape(fleet: FleetInfo): MarkShape = when {
    fleet.isWaiting -> MarkShape.Bar
    fleet.state == "running" -> MarkShape.Half
    fleet.succeeded -> MarkShape.Circle
    fleet.isFinished -> MarkShape.Square
    else -> MarkShape.Ring
}

internal fun fleetWord(fleet: FleetInfo, color: Palette): Pair<String, androidx.compose.ui.graphics.Color> = when {
    fleet.state == "waiting" -> "needs you" to color.blocked

    fleet.state == "running" -> "running" to color.working

    fleet.state == "quiet" -> (fleet.quietSeconds?.let { "quiet ${it}s" } ?: "quiet") to color.idle

    fleet.isIdle -> "shell · idle" to color.idle

    fleet.succeeded -> "done" to color.done

    // A run the kernel killed has no exit code, and showing one would call a death a clean finish.
    fleet.signal != null -> "killed · signal ${fleet.signal}" to color.blocked

    fleet.exitCode != null -> "failed · exit ${fleet.exitCode}" to color.blocked

    fleet.isFinished -> "ended · no status" to color.blocked

    else -> fleet.state to color.idle
}
