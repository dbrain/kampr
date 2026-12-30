package dev.kampr.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Bundle
import dev.kampr.shared.push.ADOPTION_CHANNEL
import dev.kampr.shared.push.ADOPTION_NOTIFICATION_ID
import dev.kampr.shared.push.APPROVAL_CHANNEL
import dev.kampr.shared.push.APPROVAL_NOTIFICATION_ID
import dev.kampr.shared.push.BLOCKED_CHANNEL
import dev.kampr.shared.push.BLOCKED_NOTIFICATION_ID
import dev.kampr.shared.push.DONE_CHANNEL
import dev.kampr.shared.push.DONE_NOTIFICATION_ID
import dev.kampr.shared.push.KIND_RULE
import dev.kampr.shared.push.Notice
import dev.kampr.shared.push.RULE_CHANNEL
import dev.kampr.shared.push.RULE_NOTIFICATION_ID
import dev.kampr.shared.util.httpsUrl

// The kinds the node sends, and the slots they land in. `wire` is the word in the payload
// (`kampr_push::note::Kind`); a payload with no `kind` at all is from a node that only ever sent
// one, so it is the blocked one.
//
// The importances differ because the events do. A question is waiting on a person and is worth
// the screen; an agent's approvals come in bursts, so they sound without taking the screen; an agent that finished is worth knowing about without taking it over, which is what
// IMPORTANCE_DEFAULT buys — it makes a sound and does not heads-up. A user who wants even less
// than that can turn the channel down without touching the other.
enum class NoteKind(
    val wire: String,
    val channel: String,
    val id: Int,
    val label: String,
    val importance: Int,
) {
    Blocked("blocked", BLOCKED_CHANNEL, BLOCKED_NOTIFICATION_ID, "Blocked agents", NotificationManager.IMPORTANCE_HIGH),
    Done("done", DONE_CHANNEL, DONE_NOTIFICATION_ID, "Finished agents", NotificationManager.IMPORTANCE_DEFAULT),
    Adoption("adoption", ADOPTION_CHANNEL, ADOPTION_NOTIFICATION_ID, "Container adoptions", NotificationManager.IMPORTANCE_DEFAULT),
    Approval("approval", APPROVAL_CHANNEL, APPROVAL_NOTIFICATION_ID, "Agent approvals", NotificationManager.IMPORTANCE_DEFAULT),
    Rule(KIND_RULE, RULE_CHANNEL, RULE_NOTIFICATION_ID, "Automations", NotificationManager.IMPORTANCE_DEFAULT),
    ;

    // Null for a kind that is one notification; a rule's notices are each their own.
    fun slot(notice: Notice?): String? = notice?.tag.takeIf { this == Rule }

    companion object {
        fun of(wire: String?): NoteKind = entries.firstOrNull { it.wire == wire } ?: Blocked
    }
}

// A summary that says there is *less* outstanding than there was: the pane that was dealt with
// somewhere else leaves the shade, the rest stay named, and nothing buzzes. A phone that vibrates
// to report work being taken away is a phone that gets muted.
fun postAgentResync(context: Context, kind: NoteKind, title: String, body: String, pane: String?, approval: String? = null, notice: Notice? = null) {
    val manager = context.getSystemService(NotificationManager::class.java) ?: return
    // A resync corrects a notification; it never conjures one. Somebody who swiped it away has
    // already dealt with it, and posting a quieter copy of what they dismissed is the app arguing
    // with them.
    val slot = kind.slot(notice)
    if (manager.activeNotifications.none { it.id == kind.id && it.tag == slot }) return
    post(context, manager, kind, title, body, pane, approval, notice, alert = false)
}

fun clearAgentNotification(context: Context, kind: NoteKind, notice: Notice? = null) {
    context.getSystemService(NotificationManager::class.java)?.cancel(kind.slot(notice), kind.id)
}

fun postAgentNotification(context: Context, kind: NoteKind, title: String, body: String, pane: String?, approval: String? = null, notice: Notice? = null) {
    val manager = context.getSystemService(NotificationManager::class.java) ?: return
    // An agent asks in bursts. The first ask sounds; the ones after it, while it is still in the
    // shade, update it quietly, so a busy agent is one alert rather than a phone that buzzes per
    // command.
    val quiet = kind == NoteKind.Approval && manager.activeNotifications.any { it.id == kind.id }
    post(context, manager, kind, title, body, pane, approval, notice, alert = !quiet)
}

private fun post(
    context: Context,
    manager: NotificationManager,
    kind: NoteKind,
    title: String,
    body: String,
    pane: String?,
    approval: String?,
    notice: Notice?,
    alert: Boolean,
) {
    manager.createNotificationChannel(NotificationChannel(kind.channel, kind.label, kind.importance))
    // One pane opens that pane in its conversation view — the view a blocked agent can be
    // answered from without leasing a terminal, and the view a finished one's work is read in. No
    // pane opens the triage list, because picking one of three for the user would be picking
    // wrong two times in three.
    val intent = when {
        kind == NoteKind.Rule && notice != null -> openingRule(context, notice)
        kind == NoteKind.Approval && approval != null -> opening(context).putExtra("approval", approval)
        kind == NoteKind.Approval -> opening(context).putExtra("screen", "agents")
        pane != null -> opening(context).putExtra("pane", pane).putExtra("view", "conversation")
        else -> opening(context).putExtra("screen", "herd")
    }
    val builder = Notification.Builder(context, kind.channel)
        .setContentTitle(title)
        .setContentText(body)
        .setStyle(Notification.BigTextStyle().bigText(body))
        .setSmallIcon(R.drawable.ic_kampr_notification)
        .setAutoCancel(true)
        // This is what stops an update to a notification already in the shade alerting a
        // second time.
        .setOnlyAlertOnce(!alert)
        .setContentIntent(
            PendingIntent.getActivity(
                context,
                // Per kind: two PendingIntents that differ only in their extras and share a
                // request code are the *same* intent to the system, so the second `notify`
                // would deep-link to the first one's pane.
                requestCode(kind, notice),
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            ),
        )
    // A node that says how the question can be answered is answered in place (docs/16); an approval
    // from one that does not opens the app with the decision in hand.
    if (notice?.asked != null) {
        for (action in answers(context, kind, notice)) builder.addAction(action)
        builder.addExtras(Bundle().apply { putString(QUESTION, notice.asked) })
    } else if (kind == NoteKind.Approval && approval != null) {
        for ((index, decision) in listOf("allow" to "Allow", "deny" to "Deny").withIndex()) {
            val answer = opening(context).putExtra("approval", approval).putExtra("decision", decision.first)
            val pending = PendingIntent.getActivity(
                context,
                kind.id * ACTION_CODES + index + 1,
                answer,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            builder.addAction(Notification.Action.Builder(Icon.createWithResource(context, R.drawable.ic_kampr_notification), decision.second, pending).build())
        }
    }
    manager.notify(kind.slot(notice), kind.id, builder.build())
}

private const val ACTION_CODES = 100

// Clear of every kind's own small codes.
private const val RULE_CODES = 1 shl 30

internal fun requestCode(kind: NoteKind, notice: Notice?): Int = kind.slot(notice)?.let { it.hashCode() or RULE_CODES } ?: kind.id

// What the notice asks, whichever kind of question it is.
internal val Notice.asked: String? get() = act?.id ?: answer?.id

// A pane, else the address, else a screen. The action is what keeps two notices whose tags share a
// request code apart.
internal fun openingRule(context: Context, notice: Notice): Intent {
    val url = notice.url?.let(::httpsUrl)
    if (notice.pane == null && url != null) return Intent(Intent.ACTION_VIEW, Uri.parse(url)).setFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    val open = opening(context).setAction(notice.tag)
    return if (notice.pane != null) open.putExtra("pane", notice.pane) else open.putExtra("screen", notice.screen ?: "herd")
}

internal fun opening(context: Context): Intent = Intent(context, MainActivity::class.java)
    .setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
