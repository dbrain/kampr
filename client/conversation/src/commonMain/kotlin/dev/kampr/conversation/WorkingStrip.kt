package dev.kampr.conversation

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.LIVE_TURN_ID
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.announce
import dev.kampr.shared.util.elapsedSpan
import dev.kampr.shared.util.parseIsoMillis
import dev.kampr.shared.wire.Block
import kotlinx.coroutines.delay

// What the agent is doing, named by what it is actually doing. A harness that is running `Bash`
// says `Bash`; one that is writing an answer onto its own screen says so; anything else is
// working, which is the only word left that is true. Deliberately not a rotating vocabulary of
// invented gerunds — every word here is read off the transcript, and a reader who cannot tell an
// invented word from a measured one cannot trust either.
fun workingVerb(reply: Reply?): String {
    val turns = reply?.turns ?: return "working"
    // Whichever came *last*, rather than a tool call before a preview or the other way round. A
    // call is marked running until a record says otherwise and no record is written when a harness
    // is killed, so "running" is a claim that goes stale where a preview scraped off the screen
    // this second cannot. Position is the only thing that can tell them apart.
    for (turn in turns.asReversed()) {
        if (turn.id == LIVE_TURN_ID) return "writing"
        turn.blocks.filterIsInstance<Block.Tool>().lastOrNull { it.state == TOOL_RUNNING }
            ?.let { return it.name }
    }
    return "working"
}

// How long this reply has been going, from the stamp its own first turn carries. Nothing on the
// wire says when an agent *started* — but a reply's first record was written when it started, so
// the transcript answers it without a new field and without the client having to have been
// watching. A device that reconnects mid-answer gets the real figure rather than a stopwatch that
// begins when it happened to arrive.
fun workingSince(reply: Reply?, nowMillis: Double): String? {
    val at = parseIsoMillis(reply?.at) ?: return null
    return elapsedSpan(nowMillis - at)
}

// Ticked by the second, and it is the one thing on this screen that has to be: a counter that
// moves once a minute reads as a frozen one, which is the whole complaint that the age beside a
// turn used to earn. An operator's reading rather than a measurement — there is no probe behind
// it, and it wore #285's number for a while, which measured something else entirely. It ticks only
// while it is on the screen, which is only while an agent is working.
@Composable
fun WorkingStrip(reply: Reply?, modifier: Modifier = Modifier, clock: () -> Double = ::wallClockMillis) {
    val tokens = Kampr.tokens
    var now by remember { mutableStateOf(clock()) }
    LaunchedEffect(reply?.key) {
        while (true) {
            delay(1000)
            now = clock()
        }
    }
    val verb = workingVerb(reply)
    val since = workingSince(reply, now)
    val shown = verb.replaceFirstChar { it.uppercase() }
    val said = if (since == null) "$shown…" else "$shown… $since"
    Row(
        modifier.fillMaxWidth().announce(verb),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        SpinnerRing(tokens.color.working)
        KText(said, tokens.type.caption, tokens.color.dim)
    }
}

@Composable
private fun SpinnerRing(color: Color) {
    val still = LocalReduceMotion.current
    val turn = if (still) null else rememberInfiniteTransition().animateFloat(0f, 360f, infiniteRepeatable(tween(1000, easing = LinearEasing)))
    Canvas(Modifier.size(13.dp).graphicsLayer { rotationZ = turn?.value ?: 0f }) {
        val stroke = Stroke(1.6.dp.toPx(), cap = StrokeCap.Round)
        drawArc(color.copy(alpha = 0.25f), 0f, 360f, false, style = stroke)
        drawArc(color, -90f, 100f, false, style = stroke)
    }
}
