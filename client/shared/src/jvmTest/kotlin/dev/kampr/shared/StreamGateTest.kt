package dev.kampr.shared

import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.GATE_HEADER
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.ui.AppPaneIo
import dev.kampr.shared.ui.AppState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.test.Test
import kotlin.test.assertEquals

// An Android player fetches its stream itself, so the gate every other request carries reaches it
// only through the pane's io.
class StreamGateTest {
    @Test
    fun aPlayerIsHandedTheGateOfAGatedNodeAndNothingOtherwise() {
        val scope = CoroutineScope(SupervisorJob())
        try {
            val gated = AppState(scope, prefs = MemoryPrefs(), derived = Endpoint("https://node", "kmp_tok", "s3cret"))
            assertEquals(mapOf(GATE_HEADER to "s3cret"), AppPaneIo(gated).streamHeaders)

            val open = AppState(scope, prefs = MemoryPrefs(), derived = Endpoint("https://node", "kmp_tok"))
            assertEquals(emptyMap(), AppPaneIo(open).streamHeaders)
        } finally {
            scope.cancel()
        }
    }
}
