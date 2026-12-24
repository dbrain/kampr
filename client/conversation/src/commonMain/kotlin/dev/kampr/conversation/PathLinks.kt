package dev.kampr.conversation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import dev.kampr.conversation.md.headingOfLink
import dev.kampr.conversation.md.tapOfLink
import dev.kampr.conversation.md.textToCopy
import dev.kampr.shared.model.lookupFor
import dev.kampr.shared.model.resolvePath
import dev.kampr.shared.platform.plainTextClip
import dev.kampr.shared.ui.LocalOpenPlace
import dev.kampr.shared.ui.LocalSay
import dev.kampr.shared.ui.filePlace
import kotlinx.coroutines.launch

@Composable
fun PathLinks(paneId: String, cwd: String?, content: @Composable () -> Unit) {
    val browser = LocalUriHandler.current
    val open = LocalOpenPlace.current
    val clipboard = LocalClipboard.current
    val say = LocalSay.current
    val scope = rememberCoroutineScope()
    val handler = remember(browser, open, clipboard, say, paneId, cwd) {
        object : UriHandler {
            override fun openUri(uri: String) {
                // A section is only somewhere to go in a file, whose reader takes these before they get here.
                if (headingOfLink(uri) != null) return
                textToCopy(uri)?.let { text ->
                    scope.launch { clipboard.setClipEntry(plainTextClip(text)) }
                    say("Copied $text")
                    return
                }
                val tap = tapOfLink(uri) ?: return browser.openUri(uri)
                open(filePlace(paneId, resolvePath(tap.path, cwd), lookupFor(tap.path, cwd, tap.near)))
            }
        }
    }
    CompositionLocalProvider(LocalUriHandler provides handler, content = content)
}
