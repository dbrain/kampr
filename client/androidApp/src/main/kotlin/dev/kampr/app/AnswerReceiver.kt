package dev.kampr.app

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import dev.kampr.shared.push.Notice
import dev.kampr.shared.push.UnifiedPushEndpoints
import dev.kampr.shared.push.notTaken
import dev.kampr.shared.wire.Wire
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

internal const val QUESTION = "dev.kampr.question"
private const val NOTICE = "notice"
private const val KIND = "kind"
private const val KEY = "key"
private const val WORDS = "words"

// The shade draws three.
private const val MOST_ACTIONS = 3

// One slot per kind, clear of the kinds' own: the question may have been replaced meanwhile.
private const val FAILED_IDS = 10_000

internal fun answers(context: Context, kind: NoteKind, notice: Notice): List<Notification.Action> {
    val options = notice.act?.choices ?: notice.answer?.options.orEmpty()
    val words = options.firstOrNull { it.text }
    val pressed = options.filterNot { it.text }.take(MOST_ACTIONS - if (words == null) 0 else 1)
    val icon = Icon.createWithResource(context, R.drawable.ic_kampr_notification)
    return (pressed + listOfNotNull(words)).map { choice ->
        val intent = Intent(context, AnswerReceiver::class.java)
            // Two intents that differ only in their extras are one to the system.
            .setAction("${notice.asked}/${choice.key}")
            .putExtra(NOTICE, Wire.json.encodeToString(Notice.serializer(), notice))
            .putExtra(KIND, kind.name)
            .putExtra(KEY, choice.key)
        // The typed words are written into the intent, which only a mutable one allows.
        val mutability = when {
            !choice.text -> PendingIntent.FLAG_IMMUTABLE
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> PendingIntent.FLAG_MUTABLE
            else -> 0
        }
        val pending = PendingIntent.getBroadcast(context, requestCode(kind, notice), intent, PendingIntent.FLAG_UPDATE_CURRENT or mutability)
        Notification.Action.Builder(icon, choice.label, pending).apply {
            if (choice.text) addRemoteInput(RemoteInput.Builder(WORDS).setLabel(choice.label).build())
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setAuthenticationRequired(true)
        }.build()
    }
}

// Answers a question from its notification, over HTTP with this device's own token, without the
// app being opened (docs/16).
class AnswerReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val notice = intent.getStringExtra(NOTICE)?.let { runCatching { Wire.json.decodeFromString(Notice.serializer(), it) }.getOrNull() } ?: return
        val kind = NoteKind.entries.firstOrNull { it.name == intent.getStringExtra(KIND) } ?: return
        val key = intent.getStringExtra(KEY) ?: return
        val words = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(WORDS)?.toString()
        // Android below 12 has no way to ask for the unlock itself.
        if (context.getSystemService(KeyguardManager::class.java)?.isDeviceLocked == true) {
            return settled(context, kind, notice, "Unlock this phone to answer.")
        }
        val held = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                settled(context, kind, notice, UnifiedPushEndpoints.answer(context, notice, key, words))
            } finally {
                held.finish()
            }
        }
    }

    private fun settled(context: Context, kind: NoteKind, notice: Notice, why: String?) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val slot = kind.slot(notice)
        val standing = manager.activeNotifications.firstOrNull { it.id == kind.id && it.tag == slot }?.notification?.extras?.getString(QUESTION)
        if (standing == notice.asked) manager.cancel(slot, kind.id)
        if (why == null) return
        val open = when {
            kind == NoteKind.Rule -> openingRule(context, notice)
            notice.pane == null -> opening(context).putExtra("screen", "agents")
            else -> opening(context).putExtra("pane", notice.pane).putExtra("view", "conversation")
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        manager.notify(
            slot,
            kind.id + FAILED_IDS,
            Notification.Builder(context, kind.channel)
                .setContentTitle(notice.notTaken)
                .setContentText(why)
                .setStyle(Notification.BigTextStyle().bigText(why))
                .setSmallIcon(R.drawable.ic_kampr_notification)
                .setAutoCancel(true)
                .setContentIntent(PendingIntent.getActivity(context, requestCode(kind, notice) + FAILED_IDS, open, flags))
                .build(),
        )
    }
}
