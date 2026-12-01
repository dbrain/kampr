package dev.kampr.shared

import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import dev.kampr.shared.ui.commandKeys
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals

private fun pressK() {
    js("window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', code: 'KeyK', ctrlKey: true, bubbles: true, cancelable: true }))")
}

class BrowserCommandKeysTest {
    // A host that left and is still listening acts on a chord meant for the one standing.
    @Test
    fun aChordReachesTheHostsOnScreenAndNoneThatLeft() = runTest {
        var hosts by mutableStateOf(listOf("a"))
        val pressed = mutableListOf<String>()
        val page = HandDrivenPage(this) {
            for (host in hosts) {
                key(host) {
                    Modifier.commandKeys { _, _ ->
                        pressed += host
                        false
                    }
                }
            }
        }
        try {
            for (on in listOf(listOf("a"), listOf("b", "a"), listOf("b"), emptyList(), listOf("c"))) {
                hosts = on
                page.settle()
                pressed.clear()
                pressK()
                assertEquals(on.toSet(), pressed.toSet())
            }
        } finally {
            page.close()
        }
    }
}
