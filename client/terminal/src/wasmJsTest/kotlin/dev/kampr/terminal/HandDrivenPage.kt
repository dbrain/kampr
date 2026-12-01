package dev.kampr.terminal

import androidx.compose.runtime.AbstractApplier
import androidx.compose.runtime.BroadcastFrameClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Composition
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Recomposer
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.platform.ViewConfiguration
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent

private object Inert : AbstractApplier<Any?>(null) {
    override fun insertTopDown(index: Int, instance: Any?) = Unit
    override fun insertBottomUp(index: Int, instance: Any?) = Unit
    override fun remove(index: Int, count: Int) = Unit
    override fun move(from: Int, to: Int, count: Int) = Unit
    override fun onClear() = Unit
}

private object Untouched : ViewConfiguration {
    override val longPressTimeoutMillis = 0L
    override val doubleTapTimeoutMillis = 0L
    override val doubleTapMinTimeMillis = 0L
    override val touchSlop = 0f
}

// A composition whose frames are sent by hand, over the page's real DOM.
@OptIn(ExperimentalCoroutinesApi::class)
internal class HandDrivenPage(private val scope: TestScope, content: @Composable () -> Unit) {
    private val clock = BroadcastFrameClock()
    private val recomposer = Recomposer(scope.coroutineContext + clock)
    private val running = scope.launch(clock) { recomposer.runRecomposeAndApplyChanges() }
    private val composition = Composition(Inert, recomposer)

    init {
        composition.setContent {
            CompositionLocalProvider(
                LocalDensity provides Density(1f),
                LocalLayoutDirection provides LayoutDirection.Ltr,
                LocalViewConfiguration provides Untouched,
                content = content,
            )
        }
    }

    val asksForFrames: Boolean get() = clock.hasAwaiters

    fun settle() {
        repeat(SETTLE_FRAMES) {
            Snapshot.sendApplyNotifications()
            scope.runCurrent()
            clock.sendFrame(it * FRAME_NANOS)
        }
        scope.runCurrent()
    }

    fun close() {
        composition.dispose()
        recomposer.cancel()
        running.cancel()
    }
}

private const val SETTLE_FRAMES = 10
private const val FRAME_NANOS = 16_000_000L
