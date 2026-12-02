package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.ComposeViewport
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlin.test.Test
import kotlin.test.assertTrue

private fun stage(): org.w3c.dom.Element = js(
    "(function () { var d = document.createElement('div'); d.id = 'hint-stage'; document.body.appendChild(d); return d; })()",
)

private fun strike() {
    js("(function () { var d = document.getElementById('hint-stage'); if (d) d.remove(); })()")
}

private fun read(): String = js(
    """
    (function () {
        var out = [];
        (function walk(root) {
            root.querySelectorAll('*').forEach(function (e) {
                if (e.hasAttribute('aria-label')) out.push(e.getAttribute('aria-label'));
                if (e.shadowRoot) walk(e.shadowRoot);
            });
        })(document.getElementById('hint-stage'));
        return out.join('|');
    })()
    """,
)

private suspend fun pause(ms: Long) = withContext(Dispatchers.Default) { delay(ms) }

private var up by mutableStateOf(false)
private var hinted by mutableStateOf(false)
private var label by mutableStateOf("Before")

// A screen reader's copy of the page, which a hint over one control must not freeze.
class BrowserHintReaderTest {
    @Test
    fun theReadersCopyOfThePageFollowsItAfterAHintHasComeAndGone() = runTest {
        up = true
        ComposeViewport(stage(), configure = { isA11YEnabled = true }) {
            if (up) {
                Column {
                    Box(Modifier.size(90.dp, 40.dp).semantics { contentDescription = label })
                    if (hinted) {
                        Popup(offset = IntOffset(0, 60), properties = PopupProperties(focusable = false)) {
                            Box(Modifier.size(40.dp, 20.dp).semantics { contentDescription = "hint" })
                        }
                    }
                }
            }
        }
        pause(1500)
        val first = read()
        hinted = true
        pause(800)
        val during = read()
        hinted = false
        pause(800)
        val gone = read()
        label = "After"
        pause(1500)
        val last = read()
        up = false
        pause(100)
        strike()
        val seen = "first [$first] during [$during] gone [$gone] last [$last]"
        assertTrue("Before" in first, "the page was never described: $seen")
        assertTrue("After" in last && "Before" !in last, "the reader's copy stopped following the page: $seen")
    }
}
