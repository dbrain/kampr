package dev.kampr.terminal.view

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.draw
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.TerminalPalette
import dev.kampr.shared.theme.terminalPalette
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.terminal.render.GridRenderer
import dev.kampr.terminal.render.ModeSelector
import dev.kampr.terminal.render.ResolvedStyles
import dev.kampr.terminal.render.SurfaceRows
import dev.kampr.terminal.render.TextCache
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlin.math.min

// Shaped once at one size and scaled to whatever the cell is, so a miniature costs no shaping when
// it is resized or zoomed.
private val MINIATURE_SP = 11.sp

// How far a grid is enlarged past its own width to fill a taller cell, off its right-hand edge.
private const val MOST_CROPPED = 1.7f
private val MARGIN = 6.dp
private const val MINIATURE_MS = 400L

@Composable
fun TerminalMiniature(pane: PaneState, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val palette = remember(tokens) { tokens.terminalPalette() }
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val cache = remember(tokens) { TextCache(measurer, tokens.fonts.terminal) }
    val renderer = remember(cache) { GridRenderer(cache, ModeSelector()) }
    val styles = remember(palette) { ResolvedStyles(palette) }
    val rows = remember(pane) { SurfaceRows(pane) }
    ServePictures(pane, LocalPaneIo.current)
    var drawn by remember(pane) { mutableIntStateOf(Snapshot.withoutReadObservation { pane.gridRevision }) }
    LaunchedEffect(pane) {
        while (true) {
            drawn = snapshotFlow { pane.gridRevision }.first { it != drawn }
            delay(MINIATURE_MS)
        }
    }
    Spacer(
        modifier
            .fillMaxSize()
            .clipToBounds()
            .background(palette.background(pane.styles[0]))
            .drawBehind {
                drawn
                pane.pictures.revision
                // Everything else the grid is drawn from is read unobserved, or a caret moving
                // would redraw it between the beats.
                Snapshot.withoutReadObservation {
                    if (!pane.painted) return@withoutReadObservation
                    styles.sync(pane.styles)
                    cache.reprobe(MINIATURE_SP)
                    val cell = cache.metrics(MINIATURE_SP)
                    val edge = MARGIN.toPx()
                    val across = (size.width - edge * 2) / (pane.cells.cols * cell.width)
                    val down = (size.height - edge * 2) / (pane.cells.rows * cell.height)
                    val scale = down.coerceIn(across, across * MOST_CROPPED)
                    if (!scale.isFinite() || scale <= 0f) return@withoutReadObservation
                    withTransform({
                        translate(edge, edge)
                        scale(scale, scale, Offset.Zero)
                    }) {
                        draw(this, layoutDirection, drawContext.canvas, Size((size.width - edge * 2) / scale, (size.height - edge * 2) / scale)) {
                            paintGrid(renderer, rows, styles, cell.width, cell.height, pane, palette)
                        }
                    }
                }
            },
    )
}

// From the grid's top where it fits and from its live end where it does not.
private fun DrawScope.paintGrid(renderer: GridRenderer, rows: SurfaceRows, styles: ResolvedStyles, cellWidth: Float, cellHeight: Float, pane: PaneState, palette: TerminalPalette) {
    val top = min(0f, size.height - rows.liveRows * cellHeight)
    renderer.draw(
        scope = this,
        rows = rows,
        styles = styles,
        cellWidth = cellWidth,
        cellHeight = cellHeight,
        originX = 0f,
        originY = top - rows.historyRows * cellHeight,
        cursorCol = pane.cursor.col,
        cursorRow = pane.cursor.row,
        cursorOn = pane.cursor.visible,
        selection = null,
        selectionWash = palette.selectionWash,
        linkInk = palette.linkInk,
        pictures = pane.pictures,
    )
}
