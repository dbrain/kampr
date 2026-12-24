package dev.kampr.shared.push

import kotlinx.serialization.Serializable

// The node's notification payload (`kampr_push::note::Notification`), as a push service carries it
// and as `notices.watch` sends it down the socket.
@Serializable
data class Notice(
    val kind: String = "blocked",
    val title: String = "",
    val body: String = "",
    val tag: String = TAG_BLOCKED,
    val count: Int = 1,
    val pane: String? = null,
    val panes: List<NoticePane> = emptyList(),
    val alert: Boolean = true,
    val approval: String? = null,
    val answer: NoticeAnswer? = null,
)

@Serializable
data class NoticePane(val pane: String)

// The one question a notice can be answered from: which it is, and what may be pressed.
@Serializable
data class NoticeAnswer(val id: String, val options: List<NoticeChoice> = emptyList())

@Serializable
data class NoticeChoice(val key: String, val label: String, val text: Boolean = false)
