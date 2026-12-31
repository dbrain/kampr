package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.BackAction
import dev.kampr.shared.ui.IconGlyph
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LabelText
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.QuietAction
import dev.kampr.shared.ui.action
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.asHeading
import dev.kampr.shared.ui.edge
import dev.kampr.shared.ui.edgeBottom
import dev.kampr.shared.ui.named
import dev.kampr.shared.ui.readingOrder
import dev.kampr.shared.ui.touchable
import dev.kampr.shared.wire.Block

// What opening a launched conversation does, provided by whatever is holding the transcript.
// Null where nothing can open one — the fallback surface, an artboard — and a card that cannot be
// opened is not drawn at all, because an affordance that does nothing is worse than none.
val LocalOpenSub: ProvidableCompositionLocal<((Block.Sub) -> Unit)?> = staticCompositionLocalOf { null }

// The card's own line: the agent's type and what it was asked to do, which the node reads off the
// harness's own metadata. Both are optional on the wire, so the fallback has to be a sentence
// rather than an empty string.
fun subHeadline(sub: Block.Sub): String {
    val kind = sub.kind?.trim()?.takeIf { it.isNotEmpty() }
    val title = sub.title?.trim()?.takeIf { it.isNotEmpty() }
    return listOfNotNull(kind, title).joinToString(" — ").ifEmpty { "a conversation this turn launched" }
}

private val WORKER_MOST = 520.dp

// The affordance the operator asked for: *see what the agent is doing by selecting it*. A worker is
// the one call drawn as a card: it is somebody else's conversation, and the card is its door.
@Composable
fun SubCard(sub: Block.Sub, modifier: Modifier = Modifier, state: String? = null, trailing: @Composable RowScope.() -> Unit = {}) {
    val open = LocalOpenSub.current ?: return
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.md)
    val kind = sub.kind?.trim()?.takeIf { it.isNotEmpty() }
    val title = sub.title?.trim()?.takeIf { it.isNotEmpty() }
    DisableSelection {
        Row(
            modifier
                .widthIn(max = WORKER_MOST)
                .fillMaxWidth()
                .background(tokens.color.surface, shape)
                .edge(BorderSpec(1.dp, tokens.color.line), shape)
                .padding(end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier
                    .weight(1f)
                    .touchable()
                    .action("Open the conversation with ${subHeadline(sub)}", { open(sub) }, shape, state = state)
                    .padding(start = 12.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ToolGlyph(ConversationIcons.branch, tokens.color.dim)
                if (kind != null && title != null) KText(kind, tokens.type.caption, tokens.color.dim, maxLines = 1)
                KText(title ?: subHeadline(sub), tokens.type.buttonSmall, tokens.color.text, Modifier.weight(1f), maxLines = 1)
                IconGlyph(ConversationIcons.openOut, 13.dp, tokens.color.dim)
            }
            trailing()
        }
    }
}

// A launched conversation, read as one. Not a panel inside the pane's transcript: its turns belong
// to another agent and the wire refuses to inline them for exactly that reason, so this covers the
// transcript and has a way back rather than sitting inside it.
@Composable
fun SubConversationView(
    sub: Block.Sub,
    pane: PaneState,
    agent: String?,
    now: Double,
    onBack: () -> Unit,
    onOlder: (String) -> Unit,
    modifier: Modifier = Modifier,
    clock: () -> Double = ::wallClockMillis,
) {
    val tokens = Kampr.tokens
    val io = LocalPaneIo.current
    val sides = LocalSafeArea.current
    val state = pane.subOrNull(sub.id)
    val sending = state?.sends?.all.orEmpty()
    val foot = workerFoot(pane, sub.id, io.readOnly)
    val headline = subHeadline(sub)
    val turns = withLiveEdge(state?.turns?.filter { it.isVisible() }.orEmpty(), state?.live)
    val expanded = remember(sub.id) { mutableStateListOf<String>() }
    val toggle: (String) -> Unit = { key -> if (key in expanded) expanded.remove(key) else expanded.add(key) }
    val attachments = rememberAttachmentStore("${sub.id}:launched")
    val rows by remember(turns, expanded) { derivedStateOf { transcriptRows(turns, "", expanded) } }
    val stamps = remember(rows, now) { stepStamps(rows, now) }
    val cursor = state?.cursor?.takeIf { state.more }
    val leading = if (cursor != null) 1 else 0
    val left = remember(sub.id) { state?.place?.let { (key, into) -> rows.indexOfFirst { it.key == key }.takeIf { it >= 0 }?.let { it + leading to into } } }
    val listState = remember(sub.id) { LazyListState(left?.first ?: 0, left?.second ?: 0) }
    var following by remember(sub.id) { mutableStateOf(left == null) }
    var viewport by remember { mutableStateOf(0) }
    LaunchedEffect(listState) {
        snapshotFlow { Triple(listState.lastScrolledBackward, listState.canScrollForward, listState.layoutInfo.totalItemsCount) }
            .collect { (backward, below, count) ->
                following = when {
                    count == 0 -> following
                    !below -> true
                    backward -> false
                    else -> following
                }
            }
    }
    val last = rows.lastIndex + leading + sending.size
    LaunchedEffect(turns, last, sending.map { it.state }, viewport, following) {
        if (following && last >= 0) listState.requestScrollToItem(last, Int.MAX_VALUE)
    }
    FollowThought(state?.thoughts, last) {
        if (following && last >= 0) listState.requestScrollToItem(last, Int.MAX_VALUE)
    }
    state?.let { UnseenInTime(it, clock) }
    val standing by rememberUpdatedState(state)
    val drawn by rememberUpdatedState(rows to leading)
    DisposableEffect(sub.id) {
        onDispose {
            val (held, above) = drawn
            standing?.place = held.getOrNull((listState.firstVisibleItemIndex - above).coerceAtLeast(0))
                ?.takeIf { !following }
                ?.let { it.key to listState.firstVisibleItemScrollOffset }
        }
    }

    val thinking = rememberThoughtReader(state?.thoughts, pane.id, sub.id)
    val wholes = rememberWholeReader(state?.wholes, pane.id, sub.id)

    ConversationColumn(modifier.fillMaxSize().background(tokens.color.bg), bar = {
        DisableSelection {
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(tokens.color.bar)
                    .edgeBottom()
                    .readingOrder(-1f)
                    .absolutePadding(left = sides.left, right = 16.dp + sides.right, top = 3.dp, bottom = 3.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                BackAction("Back to the pane's own transcript", onBack, target = LANDSCAPE_TOUCH)
                Column(Modifier.weight(1f)) {
                    LabelText("launched", tokens.type.metaSmall, tokens.color.mute)
                    KText(
                        headline,
                        tokens.type.meta,
                        tokens.color.text,
                        Modifier.asHeading().named("Launched conversation, $headline"),
                        maxLines = 2,
                    )
                }
            }
        }
    }, transcript = {
        SelectionContainer(Modifier.fillMaxSize()) {
            Box(Modifier.fillMaxSize()) {
                if (turns.isEmpty() && sending.isEmpty()) {
                    val said = when {
                        state?.refused != null -> "could not open it: ${state.refused}"
                        state?.loaded == true -> "no messages yet"
                        else -> "fetching the conversation"
                    }
                    KText(
                        said,
                        tokens.type.caption,
                        tokens.color.mute,
                        Modifier.align(Alignment.Center).padding(horizontal = 24.dp).announce(said.replaceFirstChar { it.uppercase() }),
                    )
                }
                LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize().onSizeChanged { viewport = it.height },
                    contentPadding = PaddingValues.Absolute(
                        left = 16.dp + sides.left,
                        right = 16.dp + sides.right,
                        top = 12.dp,
                        bottom = 16.dp + if (foot == null) sides.bottom else 0.dp,
                    ),
                    verticalArrangement = Arrangement.spacedBy(0.dp),
                ) {
                    if (cursor != null) {
                        item(key = "older") {
                            DisableSelection {
                                QuietAction(
                                    "Earlier turns",
                                    { onOlder(cursor) },
                                    Modifier.fillMaxWidth().padding(bottom = 8.dp),
                                    label = "Load the earlier turns of $headline",
                                )
                            }
                        }
                    }
                    itemsIndexed(rows, key = { _, row -> row.key }) { at, row ->
                        CompositionLocalProvider(LocalThoughts provides thinking, LocalWholes provides wholes) {
                            TranscriptRowView(
                                rows, at, stamps.getOrNull(at), "", expanded, toggle,
                                attachments = attachments, now = now, agent = agent, clock = clock,
                            )
                        }
                    }
                    items(sending, key = { "sending:${it.id}" }) { send ->
                        SendingCard(
                            send,
                            agent,
                            now,
                            attachments,
                            onResend = { state?.let { tellAgain(pane, it, io, send, clock()) } },
                            onDismiss = { state?.sends?.dismiss(send.id) },
                        )
                    }
                }
                if (!following && rows.isNotEmpty()) {
                    ToEnd({ following = true }, Modifier.align(Alignment.BottomEnd).padding(12.dp))
                }
            }
        }
    }, composer = {
        foot?.let { WorkerReply(pane, sub.id, io, it, clock, onSent = { following = true }) }
    })
}
