package dev.kampr.shared.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.kampr.shared.net.AnswerApi
import dev.kampr.shared.platform.Prefs
import dev.kampr.shared.push.LiveNotices
import dev.kampr.shared.push.Notice
import dev.kampr.shared.push.Shade
import dev.kampr.shared.push.TAG_ADOPTION
import dev.kampr.shared.push.TAG_BLOCKED
import dev.kampr.shared.push.TAG_DONE
import dev.kampr.shared.wire.ClientMsg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

private const val KEY_OFF = "notices.off"

// Whether closing the window leaves the app running behind its icon. Read by the desktop's own
// window, which has no `AppState` to ask.
const val KEY_TRAY = "window.tray"

// Notifications this app raises itself, off its own socket (docs/16): the desktop build, which has
// no push service to be woken by.
class SocketNotices(
    private val scope: CoroutineScope,
    private val prefs: Prefs,
    val shade: Shade,
    private val api: () -> AnswerApi?,
    watching: () -> Set<String>,
    private val send: (ClientMsg) -> Unit,
    private val open: (Notice) -> Unit,
) {
    var on: Boolean by mutableStateOf(prefs.get(KEY_OFF) == null)
        private set

    var trays: Boolean by mutableStateOf(prefs.get(KEY_TRAY) != null)
        private set

    private var served = false

    // The shade answers on a thread of its own.
    private val live: LiveNotices = LiveNotices(
        shade,
        watching,
        open = { notice -> scope.launch { open(notice) } },
        answer = { notice, key, text -> scope.launch { press(notice, key, text) } },
    )

    private suspend fun press(notice: Notice, key: String, text: String?) {
        val why = when (val api = api()) {
            null -> "This app is not signed in to a node."
            else -> api.answer(notice, key, text)
        }
        if (why != null) live.failed(notice, why)
    }

    fun connected(served: Boolean) {
        this.served = served
        if (served && on) send(ClientMsg.NoticesWatch)
    }

    fun take(notice: Notice) {
        if (on) live.take(notice)
    }

    fun reconcile(anyBlocked: Boolean, anyDone: Boolean, anyAdoptionFailing: Boolean) {
        if (!anyBlocked) live.close(TAG_BLOCKED)
        if (!anyDone) live.close(TAG_DONE)
        if (!anyAdoptionFailing) live.close(TAG_ADOPTION)
    }

    fun turn(on: Boolean) {
        this.on = on
        prefs.set(KEY_OFF, if (on) null else "1")
        if (!on) live.closeAll()
        if (served) send(if (on) ClientMsg.NoticesWatch else ClientMsg.NoticesUnwatch)
    }

    fun tray(on: Boolean) {
        trays = on
        prefs.set(KEY_TRAY, if (on) "1" else null)
    }
}
