package dev.kampr.shared.push

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update

// Where a client that raises its own notifications draws them. One slot per tag: showing a second
// under the same one replaces the first.
interface Shade {
    // Whether typed words can be given in the notification itself.
    val takesWords: Boolean

    // Whether the app's window has the keyboard, so what it shows is being looked at.
    val inFront: Boolean

    // Whether the app can be closed to an icon and still be reached.
    val trays: Boolean

    // Why nothing shown here is seen, once that is known.
    val trouble: String? get() = null

    fun show(slot: String, shown: Shown)
    fun close(slot: String)
}

class Shown(
    val title: String,
    val body: String,
    val sounds: Boolean,
    val choices: List<NoticeChoice> = emptyList(),
    val onChoice: (key: String, text: String?) -> Unit = { _, _ -> },
    val onDismiss: () -> Unit = {},
    val onOpen: () -> Unit,
)

// What this client makes of the notices its own socket brings. The node sends each kind's whole
// set, and all four sets again whenever the socket comes back.
class LiveNotices(
    private val shade: Shade,
    // The panes in front of somebody now: none while the window is not focused.
    private val watching: () -> Set<String>,
    private val open: (Notice) -> Unit,
    private val answer: (Notice, key: String, text: String?) -> Unit,
) {
    // What the last notice of each tag was about. No entry means this run has heard none yet, so
    // the first set is what the herd already shows rather than news.
    private val heard = mutableMapOf<String, Heard>()

    // Touched from the shade's thread as well as the socket's.
    private val showing = Slots()

    private class Heard(val panes: Set<String>, val question: String?)

    fun take(notice: Notice) {
        val before = heard[notice.tag]
        val panes = notice.panes.mapTo(mutableSetOf()) { it.pane }
        val question = notice.answer?.id
        heard[notice.tag] = Heard(panes, question)
        // A rule's tag never comes back, so nothing is kept for one that is over.
        if (notice.count == 0 && notice.kind == KIND_RULE) heard -= notice.tag
        val seen = notice.act == null && panes.isNotEmpty() && watching().containsAll(panes)
        if (notice.count == 0 || seen) return close(notice.tag)
        val missed = before != null &&
            ((panes - before.panes).isNotEmpty() || (question != null && before.question != null && question != before.question))
        val sounds = notice.alert || missed
        // A correction to a notification somebody swiped away is not shown again.
        if (!sounds && notice.tag !in showing) return
        showing += notice.tag
        shade.show(
            notice.tag,
            Shown(
                title = notice.title,
                body = notice.body,
                sounds = sounds,
                choices = (notice.act?.choices ?: notice.answer?.options.orEmpty()).filter { !it.text || shade.takesWords },
                onChoice = { key, text ->
                    showing -= notice.tag
                    answer(notice, key, text)
                },
                onDismiss = { showing -= notice.tag },
                onOpen = {
                    showing -= notice.tag
                    open(notice)
                },
            ),
        )
    }

    // Beside the notice rather than over it: the question may have been replaced meanwhile.
    fun failed(notice: Notice, why: String) = shade.show(
        "${notice.tag}.failed",
        Shown(notice.notTaken, why, sounds = true, onOpen = { open(notice) }),
    )

    fun close(slot: String) {
        if (showing.remove(slot)) shade.close(slot)
    }

    fun closeAll() = showing.all().forEach(::close)
}

private class Slots {
    private val slots = MutableStateFlow(emptySet<String>())

    operator fun contains(slot: String) = slot in slots.value
    operator fun plusAssign(slot: String) = slots.update { it + slot }
    operator fun minusAssign(slot: String) = slots.update { it - slot }
    fun remove(slot: String): Boolean = slot in slots.getAndUpdate { it - slot }
    fun all(): Set<String> = slots.value
}
