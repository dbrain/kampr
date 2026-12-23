package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.SoftwareKeyboardController
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.StyleTable
import dev.kampr.shared.platform.Clipping
import dev.kampr.shared.platform.LocalClipboardRead
import dev.kampr.shared.platform.LocalReduceMotion
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalConnectionStatus
import dev.kampr.shared.ui.LocalCovered
import dev.kampr.shared.ui.LocalPaneChrome
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalSafeArea
import dev.kampr.shared.ui.PaneChrome
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.SafeArea
import dev.kampr.shared.ui.keyboardInset
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.Cursor
import dev.kampr.shared.wire.PanePrefs
import dev.kampr.shared.wire.RowDiff
import dev.kampr.shared.wire.Run
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.terminal.view.BOTTOM_CHROME_TAG
import dev.kampr.terminal.view.TerminalView

internal object HushIo : PaneIo {
    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String) = PanePrefs()
}

// A zoom the operator picked, returned the way the node returns one. It matters because the
// fit-to-width default a test pane opens at never overflows sideways, and a pane the operator has
// made readable overflows *both* axes — which is the ordinary phone case and its own set of rules.
internal object ReadableIo : PaneIo {
    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String) = PanePrefs(mapOf("zoom" to "1.2"))
}

// A 1080x2400 phone, and a herdr pane as the node actually serves one. Named rather than inlined
// so an assertion can say "below the header" rather than "on screen somewhere". Everything here is
// under one object because the package is full of per-file `PANE`s and `shellPane`s.
internal object Phone {
    const val PANE = "01JKAMPRNODE0000000000000/w1:p1"

    // The header the pane screen measures and hands down.
    val HEADER = 96.dp
    val BARS = SafeArea(top = 32.dp, bottom = 46.dp)

    // Gboard. `bottom` is zero because the keyboard is drawn over the navigation bar —
    // `KeyboardFloor` is what takes it, and SafeAreaValueTest pins that.
    val KEYBOARD = SafeArea(top = 32.dp, bottom = 0.dp, ime = 320.dp)

    // The shipped faces, because the cell height is the grid: a runner's system monospace fitted a
    // 40-row grid that overflows on the phone, and every "has to overflow" guard tripped on it.
    fun tokens() = tokensFor(SoftTheme, TypeScale.Phone)

    // The desktop's row count, a few lines of output at the top, the caret on the last of them,
    // and the whole rest of the grid blank. The caret is nowhere near the bottom of the grid,
    // which is the case a bottom-pinned surface gets wrong — and everything under those few lines
    // is blank tail, which is the case a surface a hand can drag to the end of the grid gets wrong.
    fun shell(rows: Int = 40, caretRow: Int = 3): PaneState = grid(rows, caretRow, written = caretRow)

    // The same grid after a full-screen redraw: every row of it written, and the caret left in the
    // middle where the program put it. The record continues *below* the caret here, so the caret's
    // floor sits above the end of it — which is the pane a hand clamped at that floor could not
    // reach the last rows of (#428), and the pane whose bottom really is the bottom of the grid.
    fun filled(rows: Int = 40, caretRow: Int = 3): PaneState = grid(rows, caretRow, written = rows - 1)

    // Nothing on it at all but the place to type: a pane the desk made and no shell has written to
    // yet. Its content is one row long and it is the caret's.
    fun bare(rows: Int = 40): PaneState = grid(rows, caretRow = 0, written = -1)

    private fun grid(rows: Int, caretRow: Int, written: Int): PaneState {
        val pane = PaneState(PANE, StyleTable())
        val lines = (0..written).map { "[20:36:31 dbrain@comingclean kampr]$ line $it" }
        pane.applyReset(
            ServerMsg.GridReset(
                pane = PANE,
                cols = 94,
                rows = rows,
                rowsData = lines.mapIndexed { index, text -> RowDiff(index, listOf(Run(0, text))) },
                cursor = Cursor(lines.getOrElse(caretRow) { "" }.length, caretRow, true),
                links = emptyList(),
            ),
        )
        return pane
    }
}

// Composed the way the phone composes it: bars first, and whatever the caller does to them
// afterwards. The keyboard going up is a change to a surface that has already settled, which is
// the whole sequence — a pane composed with the keyboard already up never had a bottom to lose.
@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.phoneTerminal(
    pane: PaneState,
    session: PaneSession,
    width: Dp = 411.dp,
    height: Dp = 914.dp,
    io: PaneIo = HushIo,
    keyboard: SoftwareKeyboardController? = null,
    clipboard: String? = null,
    reduceMotion: Boolean? = null,
    covered: State<Boolean> = mutableStateOf(false),
): MutableState<SafeArea> {
    val bars = mutableStateOf(Phone.BARS)
    setContent {
        CompositionLocalProvider(
            LocalSoftwareKeyboardController provides (keyboard ?: LocalSoftwareKeyboardController.current),
            LocalTokens provides Phone.tokens(),
            LocalPaneIo provides io,
            LocalReduceMotion provides (reduceMotion ?: LocalReduceMotion.current),
            LocalClipboardRead provides (clipboard?.let { { Clipping.Words(it) } } ?: LocalClipboardRead.current),
            LocalSafeArea provides bars.value,
            LocalCovered provides covered.value,
            LocalPaneChrome provides PaneChrome(Phone.HEADER),
            // `KamprApp` provides this once above every screen, so a pane composed without it is a
            // pane with no socket — and a view that has no socket claims nothing, which is what a
            // reconnect has to be able to undo (ADR 0013 point 1: the lease ends with the socket).
            LocalConnectionStatus provides ConnectionStatus.Live("full"),
        ) {
            // The shape the phone stacks: the app root pays the keyboard once, and the pane fills
            // what is left. Nothing inside knows the keyboard is there — which is the whole point,
            // and the reason the surface has to notice that it got shorter.
            Box(Modifier.size(width, height).keyboardInset()) {
                Box(Modifier.fillMaxSize()) { TerminalView(pane, session, io) }
            }
        }
    }
    waitForIdle()
    return bars
}

// Where a row of the live grid lands on the screen, and the two edges it has to land between: the
// header the pane screen draws over the surface, and the chrome strip along the bottom. Rows run
// under both — the surface paints the whole viewport — so "on screen" means inside the content
// rectangle, not inside the window.
@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.caretLeft(pane: PaneState, session: PaneSession): Dp = with(density) { (session.grid.originX + pane.cursor.col * session.grid.cellWidth).toDp() }

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.rowTop(pane: PaneState, session: PaneSession, row: Int): Dp {
    val probe = session.grid
    val index = pane.scrollback.historyRows + row
    return with(density) { (probe.originY + index * probe.cellHeight).toDp() }
}

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.rowBottom(pane: PaneState, session: PaneSession, row: Int): Dp = rowTop(pane, session, row) + with(density) { session.grid.cellHeight.toDp() }

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.stripTop(): Dp = onNodeWithTag(BOTTOM_CHROME_TAG).getUnclippedBoundsInRoot().top

internal val columnBar = hasContentDescription("Showing columns", substring = true)

// The column bar floats over the grid, so a row behind it is no more on screen than one behind
// the key row.
@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.visibleBottom(): Dp {
    val bar = onAllNodes(columnBar).fetchSemanticsNodes().firstOrNull()
        ?: return stripTop()
    return minOf(stripTop(), with(density) { bar.boundsInRoot.top.toDp() })
}

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.onScreen(pane: PaneState, session: PaneSession, row: Int): Boolean = rowTop(pane, session, row) >= Phone.HEADER && rowBottom(pane, session, row) <= visibleBottom()
