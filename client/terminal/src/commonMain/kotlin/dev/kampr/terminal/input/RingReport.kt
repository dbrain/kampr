package dev.kampr.terminal.input

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.wire.PaneInfo
import kotlinx.coroutines.delay

// The rows a pane had before it was opened arrive in this long and are not it filling now.
internal const val RING_OPENS_MS = 1_000L

// Past the node's 3 s sweep and the way here: by now a zero that was only old has been corrected.
internal const val RING_REPORT_MS = 5_000L

// Herdr counts no rows behind a program that holds the alternate screen, and none behind a pane that
// has not filled its screen. The count is as old as the node's last sweep while the rows arrive live,
// so a zero that a ring has grown since says nothing until it has been counted again.
private class RingReport {
    var growth by mutableIntStateOf(0)
        private set
    var counted by mutableIntStateOf(0)
    var opened by mutableStateOf(false)
    private var end = 0
    private var rows = 0

    fun saw(end: Int, rows: Int) {
        if (end > this.end && opened) growth++
        if (rows == 0 && this.rows > 0) counted = growth
        this.end = end
        this.rows = rows
    }
}

@Composable
internal fun ringHidden(pane: PaneState, info: PaneInfo?): Boolean {
    val report = remember(pane.id) { RingReport() }
    val end = pane.scrollback.fromTop + pane.scrollback.totalRows
    val rows = info?.scrollbackRows ?: 0
    report.saw(end, rows)
    LaunchedEffect(report) {
        delay(RING_OPENS_MS)
        report.opened = true
    }
    LaunchedEffect(report, report.growth) {
        delay(RING_REPORT_MS)
        report.counted = report.growth
    }
    return info != null && info.provider == null && rows == 0 && report.counted == report.growth
}
