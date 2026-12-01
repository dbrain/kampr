package dev.kampr.shared

import androidx.compose.runtime.AbstractApplier
import androidx.compose.runtime.BroadcastFrameClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Composition
import androidx.compose.runtime.Recomposer
import androidx.compose.runtime.snapshots.Snapshot
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent

private object NoNodes : AbstractApplier<Any?>(null) {
    override fun insertTopDown(index: Int, instance: Any?) = Unit
    override fun insertBottomUp(index: Int, instance: Any?) = Unit
    override fun remove(index: Int, count: Int) = Unit
    override fun move(from: Int, to: Int, count: Int) = Unit
    override fun onClear() = Unit
}

// A composition whose frames are sent by hand, over the page's real DOM.
@OptIn(ExperimentalCoroutinesApi::class)
internal class HandDrivenPage(private val scope: TestScope, content: @Composable () -> Unit) {
    private val clock = BroadcastFrameClock()
    private val recomposer = Recomposer(scope.coroutineContext + clock)
    private val running = scope.launch(clock) { recomposer.runRecomposeAndApplyChanges() }
    private val composition = Composition(NoNodes, recomposer).also { it.setContent(content) }

    val asksForFrames: Boolean get() = clock.hasAwaiters

    fun settle() = repeat(SETTLE_FRAMES) {
        Snapshot.sendApplyNotifications()
        scope.runCurrent()
        clock.sendFrame(it * FRAME_NANOS)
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
