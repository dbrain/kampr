package dev.kampr.conversation

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.code
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LabelText
import dev.kampr.shared.ui.Mark
import dev.kampr.shared.ui.MarkShape
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.util.elapsedSpan
import dev.kampr.shared.util.limitsWord
import dev.kampr.shared.util.parseIsoMillis
import dev.kampr.shared.wire.ContextUse
import dev.kampr.shared.wire.Running
import dev.kampr.shared.wire.Task

const val ACTIVITY_OPEN = "activity:open"

private val KNOWN_KINDS = setOf("agent", "worker", "shell", "monitor", "")
private const val NEARLY_FULL = 85

// Something running, and whether there is anything behind its row to open.
data class Launch(val task: Task, val opens: Boolean)

private fun taskOf(run: Running) = Task(
    id = run.task ?: run.call,
    kind = run.kind,
    title = listOfNotNull(run.title, run.name, run.kind).firstOrNull { it.isNotBlank() }?.trim() ?: "task",
    since = run.since,
)

// The source's own tasks, and what only the transcript knows of. The two are the same thing where
// the transcript carries the id the source names it by; without one, a source that has tasks is
// taken at its word rather than listed twice.
fun launchesOf(pane: PaneState): List<Launch> {
    val named = pane.facets.running.mapNotNull { run -> run.task?.let { it to run } }.toMap()
    val known = pane.tasks.mapTo(mutableSetOf()) { it.id }
    val tasks = runningTasks(pane).map { task ->
        val asked = named[task.id]?.title?.takeIf { task.kind == "agent" && it != task.title }
        Launch(if (asked == null) task else task.copy(title = listOfNotNull(task.title, asked).joinToString(" — ")), true)
    }
    val rest = pane.facets.running.filter { run -> run.task?.let { it !in known } ?: tasks.isEmpty() }
    return tasks + rest.map { Launch(taskOf(it), opens = it.task != null && it.kind == "agent") }
}

fun contextPercent(context: ContextUse): Int? = if (context.total <= 0) null else (context.used * 100 / context.total).coerceIn(0, 100).toInt()

fun contextWord(context: ContextUse): String = compactTokens(context.used) + (if (context.total > 0) " of ${compactTokens(context.total)}" else "") + " tokens"

private fun contextOf(pane: PaneState): ContextUse? = pane.context.takeIf { drawsFacts(pane) }

private fun limitsOf(pane: PaneState, now: Double): String? = pane.limits
    ?.takeIf { drawsFacts(pane) && pane.session?.billing?.rateLimited != true }
    ?.let { limitsWord(it, now) }

private fun contextTitle(context: ContextUse?): String = if (context != null) "Context" else "Usage"

fun launchSpoken(task: Task): String = listOf(taskLabel(task), task.kind).filter { it.isNotEmpty() }.joinToString(", ")

private fun since(task: Task, now: Double): String? = parseIsoMillis(task.since)?.let { elapsedSpan(now - it) }

// The top of the reply card: what is running on the left, how full the context is on the right, a
// rule between them because the one says nothing about the other. Opened, each is a section of its own.
@Composable
fun ActivityLine(
    pane: PaneState,
    onOpenTask: (Task) -> Unit,
    open: Boolean,
    onFold: () -> Unit,
    now: Double,
    maxHeight: Dp = Dp.Unspecified,
    worded: Boolean = true,
) {
    val launches = launchesOf(pane)
    val context = contextOf(pane)
    val limits = limitsOf(pane, now)
    if (launches.isEmpty() && context == null && limits == null) return
    val tokens = Kampr.tokens
    val ended = pane.tasks.filter { it.state == "ended" }
    val spoken = launches.joinToString { launchSpoken(it.task) }
    Column(
        Modifier
            .fillMaxWidth()
            .heightIn(max = maxHeight)
            // Without the stopwatches: this is read again whenever it changes, and they change every second.
            .then(if (launches.isEmpty()) Modifier else Modifier.announce("${launches.size} running${if (open) "" else ", folded"}: $spoken")),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .touchable(LocalTouch.current)
                .action(if (open) "Hide the activity" else "Show the activity", onFold, selected = open)
                .padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (open) {
                val heading = when {
                    launches.isNotEmpty() -> "${launches.size} running"
                    ended.isNotEmpty() -> "Finished"
                    else -> contextTitle(context)
                }
                Row(Modifier.weight(1f)) { Heading(heading, context.takeIf { launches.isEmpty() && ended.isEmpty() }) }
            } else {
                Row(
                    Modifier.weight(1f),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(7.dp),
                ) {
                    if (launches.isNotEmpty()) {
                        val newest = launches.sortedBy { parseIsoMillis(it.task.since) ?: 0.0 }.last().task
                        Mark(quietWorking(), MarkShape.Circle, 6.dp)
                        KText("${launches.size} running", tokens.type.captionSmall, tokens.color.dim, maxLines = 1)
                        // A command in the sans face reads `--` as one dash.
                        val face = if (newest.kind == "shell") tokens.code(tokens.type.metaSmall) else tokens.type.captionSmall
                        KText("· ${taskLabel(newest)}", face, tokens.color.mute, Modifier.weight(1f, fill = false), maxLines = 1)
                        if (launches.size == 1) since(newest, now)?.let { KText(it, tokens.type.captionSmall, tokens.color.mute, maxLines = 1) }
                    }
                }
                if (launches.isNotEmpty() && context != null) {
                    Box(Modifier.width(1.dp).height(14.dp).background(tokens.color.text.copy(alpha = 0.18f)))
                }
                if (context != null) {
                    ContextGlance(context, worded)
                } else if (limits != null && launches.isEmpty()) {
                    KText(limits, tokens.type.captionSmall, tokens.color.mute, maxLines = 1)
                }
            }
            IconGlyph(if (open) ConversationIcons.chevronUp else ConversationIcons.chevronDown, 10.dp, tokens.color.mute)
        }
        if (open) {
            Column(
                Modifier
                    .weight(1f, fill = false)
                    .verticalScroll(rememberScrollState())
                    .padding(start = 16.dp, end = 16.dp, bottom = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (launches.isNotEmpty()) {
                    Section(null) {
                        val all = launches.map { it.task }
                        launches.forEach { (task, opens) -> TaskRow(task, all, now, onOpenTask.takeIf { opens }) }
                    }
                }
                if (ended.isNotEmpty()) Section("Finished".takeIf { launches.isNotEmpty() }) { ended.forEach { TaskRow(it, ended, now, onOpenTask) } }
                if (context != null || limits != null) {
                    Section(contextTitle(context).takeIf { launches.isNotEmpty() || ended.isNotEmpty() }, context) {
                        context?.let { use ->
                            contextPercent(use)?.let { Meter(it, Modifier.fillMaxWidth()) }
                            KText(
                                listOfNotNull(contextWord(use), contextPercent(use)?.let { "$it%" }).joinToString(" · "),
                                tokens.type.meta,
                                tokens.color.dim,
                                Modifier.padding(top = 6.dp),
                            )
                        }
                        limits?.let { KText(it, tokens.type.meta, tokens.color.dim, Modifier.padding(top = 4.dp)) }
                    }
                }
            }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(tokens.color.line))
    }
}

// The ring is beside the word here because on a phone's line it is alone.
@Composable
private fun Heading(title: String, context: ContextUse?) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        context?.let(::contextPercent)?.let { Ring(it) }
        LabelText(title, Kampr.tokens.type.sectionLabel, Kampr.tokens.color.mute)
    }
}

// The first section's heading is the line itself.
@Composable
private fun Section(title: String?, context: ContextUse? = null, content: @Composable () -> Unit) {
    val tokens = Kampr.tokens
    Column(Modifier.fillMaxWidth()) {
        if (title != null) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(tokens.color.line))
            Box(Modifier.padding(top = 10.dp, bottom = 4.dp)) { Heading(title, context) }
        }
        content()
    }
}

@Composable
private fun ContextGlance(context: ContextUse, worded: Boolean) {
    val tokens = Kampr.tokens
    val percent = contextPercent(context)
    Row(
        Modifier.named("Context, ${contextWord(context)}"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        // A size with no window to be a part of has no ring to say what it is.
        if (worded || percent == null) KText("Context", tokens.type.captionSmall, tokens.color.mute, maxLines = 1)
        percent?.let { Ring(it) }
        KText(
            percent?.let { "$it%" } ?: compactTokens(context.used),
            tokens.type.captionSmall,
            fullness(percent ?: 0, tokens.color.dim),
            maxLines = 1,
        )
    }
}

@Composable
private fun Ring(percent: Int) {
    val track = Kampr.tokens.color.text.copy(alpha = 0.16f)
    val fill = fullness(percent, Kampr.tokens.color.dim)
    Canvas(Modifier.size(14.dp)) {
        val stroke = Stroke(2.5.dp.toPx())
        val inset = stroke.width / 2
        val box = Size(size.width - stroke.width, size.height - stroke.width)
        drawArc(track, 0f, 360f, false, Offset(inset, inset), box, style = stroke)
        drawArc(fill, -90f, 360f * percent / 100f, false, Offset(inset, inset), box, style = stroke)
    }
}

@Composable
private fun Meter(percent: Int, modifier: Modifier) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.pill)
    Box(modifier.height(4.dp).background(tokens.color.text.copy(alpha = 0.12f), shape)) {
        Box(Modifier.fillMaxWidth(percent / 100f).height(4.dp).background(fullness(percent, tokens.color.mute), shape))
    }
}

@Composable
private fun fullness(percent: Int, otherwise: Color): Color = if (percent >= NEARLY_FULL) quietWorking() else otherwise

// It stands over the reply box all day, where the working colour at full strength is an alarm.
@Composable
private fun quietWorking(): Color = lerp(Kampr.tokens.color.mute, Kampr.tokens.color.working, 0.45f)

@Composable
internal fun TaskRow(task: Task, all: List<Task>, now: Double, onOpen: ((Task) -> Unit)?) {
    val tokens = Kampr.tokens
    val ended = task.state == "ended"
    val hasShell = all.any { it.parent == task.id }
    val label = if (task.kind in KNOWN_KINDS) taskLabel(task) else "${task.kind} · ${taskLabel(task)}"
    Row(
        Modifier
            .fillMaxWidth()
            .then(if (task.parent == null) Modifier else Modifier.padding(start = 20.dp))
            .touchable(LocalTouch.current)
            .then(
                if (onOpen == null) {
                    Modifier.named(launchSpoken(task))
                } else {
                    Modifier.action("Open ${taskLabel(task)}", { onOpen(task) }, state = if (ended) "ended" else "running")
                },
            )
            .padding(vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Mark(if (ended) tokens.color.mute else quietWorking(), if (ended) MarkShape.Square else MarkShape.Circle, 6.dp)
        IconGlyph(
            when (task.kind) {
                "agent", "worker" -> ConversationIcons.branch
                "shell" -> KamprIcons.tool
                else -> ConversationIcons.play
            },
            12.dp,
            tokens.color.dim,
        )
        KText(
            listOfNotNull(label, "backgrounded".takeIf { task.backgrounded }, "has a shell".takeIf { hasShell }).joinToString(" · "),
            if (task.kind == "shell") tokens.code(tokens.type.meta) else tokens.type.meta,
            tokens.color.text,
            Modifier.weight(1f),
            maxLines = 1,
        )
        if (!ended) since(task, now)?.let { KText(it, tokens.type.micro, tokens.color.mute) }
        if (onOpen != null) IconGlyph(ConversationIcons.openOut, 11.dp, tokens.color.mute)
    }
}
