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
    // Where a tap goes when there is no pane to go to: https alone, then a screen of this app.
    val url: String? = null,
    val screen: String? = null,
    val act: NoticeAct? = null,
)

// A rule's notice (docs/38). Its tag is its own, so two of them are two notifications.
const val KIND_RULE = "rule"

// The one thing waiting that a rule's notice can start or put away.
@Serializable
data class NoticeAct(val id: String, val choices: List<NoticeChoice> = emptyList())

// What a press that was refused is said under.
val Notice.notTaken: String get() = if (act == null) "Not answered: $title" else "Not done: $title"

@Serializable
data class NoticePane(val pane: String)

// The one question a notice can be answered from: which it is, and what may be pressed.
@Serializable
data class NoticeAnswer(val id: String, val options: List<NoticeChoice> = emptyList())

@Serializable
data class NoticeChoice(val key: String, val label: String, val text: Boolean = false)
