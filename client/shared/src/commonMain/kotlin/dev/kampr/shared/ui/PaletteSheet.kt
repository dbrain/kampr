package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.theme.Kampr

private val DIGITS = listOf(Key.One, Key.Two, Key.Three, Key.Four, Key.Five, Key.Six, Key.Seven, Key.Eight, Key.Nine)

@Composable
fun PaletteHost(
    items: () -> List<PaletteItem>,
    onPick: (PaletteTarget) -> Unit,
    modifier: Modifier = Modifier,
    deck: CommandDeck = remember { CommandDeck() },
    offers: (String) -> List<PaletteItem> = { emptyList() },
    search: PaletteSearch? = null,
    content: @Composable () -> Unit,
) {
    val palette = deck.palette
    val hard = LocalHardKeyboard.current
    SideEffect { deck.keyboard = hard }
    Box(modifier.commandKeys(deck::press)) {
        CompositionLocalProvider(
            LocalCommandDeck provides deck,
            LocalCovered provides (palette != null || deck.help || LocalCovered.current),
        ) { content() }
        if (palette != null) {
            key(palette) {
                CommandPalette(
                    items = remember { items() + commandItems(deck) },
                    onPick = { target ->
                        deck.palette = null
                        if (target is PaletteTarget.Run) deck.run(target.command.id) else onPick(target)
                    },
                    onDismiss = { deck.palette = null },
                    prefill = palette,
                    offers = offers,
                    search = search,
                )
            }
        }
        if (deck.help) KeyboardHelp(deck)
    }
}

private const val SEARCH_LABEL = "Search every pane and place"

// Shaped like the field it opens, so it reads as search on a phone where nobody presses ctrl+K.
@Composable
fun PaletteBar(hint: Boolean, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val deck = LocalCommandDeck.current
    val open = deck.openPalette
    val shape = RoundedCornerShape(tokens.radii.sm)
    Row(
        modifier
            .fillMaxWidth()
            .background(tokens.color.surface2, shape)
            .edge(tokens.card, shape)
            .touchable(LANDSCAPE_TOUCH)
            .action(SEARCH_LABEL, open, shape)
            .padding(horizontal = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        IconGlyph(KamprIcons.search, 13.dp, tokens.color.mute)
        KText("Search", tokens.type.captionSmall, tokens.color.mute, Modifier.weight(1f))
        commandOf(GO_TO_ANYTHING)?.let(deck.keys::label)?.takeIf { hint }?.let { KText(it, tokens.type.micro, tokens.color.mute) }
    }
}

@Composable
fun PaletteAction(target: Dp = TOUCH, modifier: Modifier = Modifier) {
    GlyphAction(KamprIcons.search, SEARCH_LABEL, Kampr.tokens.color.dim, target, modifier, onClick = LocalCommandDeck.current.openPalette)
}

@Composable
fun CommandPalette(
    items: List<PaletteItem>,
    onPick: (PaletteTarget) -> Unit,
    onDismiss: () -> Unit,
    prefill: String = "",
    offers: (String) -> List<PaletteItem> = { emptyList() },
    search: PaletteSearch? = null,
) {
    val tokens = Kampr.tokens
    var query by remember { mutableStateOf(prefill) }
    var selected by remember { mutableStateOf(0) }
    val commands = onlyCommands(query)

    // Every command is on the list, since a phone has no other way to browse them; the digits still
    // stop at nine.
    fun rows() = offers(query) + paletteSearch(items, query).let { if (onlyCommands(query)) it else it.take(PALETTE_SHOWN) }
    val shown = remember(items, query) { rows() }
    val hits = search?.rows.orEmpty()
    LaunchedEffect(search, query) { search?.typed(query) }
    DisposableEffect(search) { onDispose { search?.closed() } }
    val focus = remember { FocusRequester() }
    LaunchedEffect(focus) {
        repeat(FOCUS_FRAMES) {
            withFrameNanos { }
            if (runCatching { focus.requestFocus() }.getOrDefault(false)) return@LaunchedEffect
        }
    }
    // A digit that jumped is still in the field until it is taken back, and a return pressed with it
    // is not a second pick.
    var jumped by remember { mutableStateOf(false) }
    LaunchedEffect(jumped) {
        if (jumped) {
            withFrameNanos { }
            jumped = false
        }
    }

    fun pick(index: Int) {
        if (jumped) return
        val listed = rows()
        listed.getOrNull(index)?.let { return onPick(it.target) }
        search?.rows?.getOrNull(index - listed.size)?.let { onPick(PaletteTarget.Hit(it, search.asked ?: query)) }
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        Scrim(onDismiss, label = "Close search")
        Column(
            Modifier
                .align(Alignment.TopCenter)
                .padding(top = 64.dp, start = 16.dp, end = 16.dp)
                .widthIn(max = 560.dp)
                .width(maxWidth)
                .background(tokens.color.bar, RoundedCornerShape(tokens.radii.lg))
                .edge(tokens.chrome, RoundedCornerShape(tokens.radii.lg))
                .readingOrder(-1f)
                .onPreviewKeyEvent { event ->
                    if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                    val bare = !event.isCtrlPressed && !event.isMetaPressed && !event.isAltPressed
                    val digit = DIGITS.indexOf(event.key)
                    when {
                        event.key == Key.Escape -> onDismiss()
                        event.key == Key.Enter || event.key == Key.NumPadEnter -> pick(selected)
                        event.key == Key.DirectionDown -> selected = (selected + 1).coerceAtMost((rows().size + hits.size - 1).coerceAtLeast(0))
                        event.key == Key.DirectionUp -> selected = (selected - 1).coerceAtLeast(0)
                        event.key == Key.F && !bare && !event.isAltPressed && search?.reaches == true -> search.reach(!search.everywhere)
                        digit >= 0 && bare && !event.isShiftPressed -> pick(digit)
                        else -> return@onPreviewKeyEvent false
                    }
                    true
                }
                .padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            KField(
                hint = "Search panes, hosts, paths, agents…",
                text = query,
                modifier = Modifier.focusRequester(focus),
                style = tokens.type.body,
                label = "Search panes and places",
                onSubmit = { pick(selected) },
                // A browser's text input and a soft keyboard deliver the digit as text, never as the
                // key event the handler above listens for, so the jump is read off the edit too.
                onText = { edited ->
                    val digit = jumpDigit(query, edited)
                    if (digit != null && digit < rows().size) {
                        pick(digit)
                        jumped = true
                    } else {
                        query = edited
                        selected = 0
                    }
                },
            )
            if (!commands) search?.let { ReachChoice(it) }
            if (shown.isEmpty() && hits.isEmpty()) {
                KText("Nothing matches.", tokens.type.caption, tokens.color.mute, Modifier.padding(8.dp))
            }
            Column(
                Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                shown.forEachIndexed { index, item ->
                    PaletteRow(index, item, index == selected) { onPick(item.target) }
                }
                search?.let { FoundSections(it, shown.size, selected) { row -> onPick(PaletteTarget.Hit(row, it.asked ?: query)) } }
            }
            KText(
                when {
                    commands -> "1–9 run · ↑↓ move · Enter run · Esc close"
                    search?.reaches == true -> "1–9 jump · ↑↓ move · Enter open · Ctrl+F everywhere · > commands · Esc close"
                    else -> "1–9 jump · ↑↓ move · Enter open · > commands · Esc close"
                },
                tokens.type.micro,
                tokens.color.mute,
                Modifier.padding(horizontal = 8.dp),
            )
        }
    }
}

private fun jumpDigit(before: String, after: String): Int? {
    if (after.length != before.length + 1 || !after.startsWith(before)) return null
    val typed = after.last()
    return if (typed in '1'..'9') typed - '1' else null
}

@Composable
private fun PaletteRow(index: Int, item: PaletteItem, selected: Boolean, onClick: () -> Unit) {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.sm)
    val into = remember { BringIntoViewRequester() }
    LaunchedEffect(selected) { if (selected) into.bringIntoView() }
    Row(
        Modifier
            .bringIntoViewRequester(into)
            .fillMaxWidth()
            .let { if (selected) it.background(tokens.color.raise, shape) else it }
            .action(listOfNotNull("${index + 1}: ${item.title}", item.detail, item.chord, "hidden by a filter".takeIf { item.hidden }).joinToString(", "), onClick, shape, role = Role.Button, selected = selected)
            .padding(horizontal = 8.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        KText(if (index < PALETTE_SHOWN) "${index + 1}" else " ", tokens.type.meta, if (selected) tokens.color.accent else tokens.color.mute)
        Box(Modifier.width(8.dp), contentAlignment = Alignment.Center) {
            item.status?.let { StatusMark(it, 7.dp) }
        }
        Column(Modifier.weight(1f)) {
            KText(item.title, tokens.type.cardTitle, tokens.color.text, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            if (item.detail.isNotEmpty()) {
                KText(item.detail, tokens.type.meta, tokens.color.mute, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            }
        }
        if (item.hidden) KText("hidden", tokens.type.micro, tokens.color.mute)
        item.chord?.let { ChordCap(it) }
    }
}
