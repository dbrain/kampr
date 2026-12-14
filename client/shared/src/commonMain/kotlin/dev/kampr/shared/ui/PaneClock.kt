package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest

// One clock for everything a pane counts. `now` moves every second for the counters a reader
// watches (a retry, a reset, a running task), and only while one of them is composed; `minute`
// moves on the minute for the transcript's stamps, which are re-bucketed on every read and are not
// worth a wake a second.
//
// `read` is a member and the class is @Stable: on Kotlin/Wasm a top-level initialiser in this file
// would move the class's Compose `$stable` into a lazy initialiser that another module's getter
// never runs (f4caeb9d, scripts/wasm-stability-check.py).
@Stable
class PaneClock(private val read: () -> Double) {
    private var seconds by mutableStateOf(read())
    var minute by mutableStateOf(seconds)
        private set
    internal var watchers by mutableIntStateOf(0)
        private set

    val now: Double
        @Composable get() {
            DisposableEffect(this) {
                watchers++
                onDispose { watchers-- }
            }
            return seconds
        }

    internal fun tick() {
        seconds = read()
    }

    // How long until the wall's next minute, read now.
    internal fun turnMinute(): Long {
        tick()
        minute = seconds
        return MINUTE_MS - (seconds.toLong() % MINUTE_MS)
    }

    companion object {
        internal const val MINUTE_MS = 60_000L
        internal const val SECOND_MS = 1_000L
    }
}

@Composable
fun rememberPaneClock(read: () -> Double): PaneClock {
    val clock = remember { PaneClock(read) }
    LaunchedEffect(clock) {
        var wait = PaneClock.MINUTE_MS - (clock.minute.toLong() % PaneClock.MINUTE_MS)
        while (true) {
            delay(wait)
            wait = clock.turnMinute()
        }
    }
    LaunchedEffect(clock) {
        snapshotFlow { clock.watchers > 0 }.collectLatest { watched ->
            if (!watched) awaitCancellation()
            while (true) {
                clock.tick()
                delay(PaneClock.SECOND_MS)
            }
        }
    }
    return clock
}
