package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.paneTitle
import dev.kampr.shared.net.ALL_PANES
import dev.kampr.shared.net.PushApi
import dev.kampr.shared.net.PushRule
import dev.kampr.shared.net.PushState
import dev.kampr.shared.net.wallClockMillis
import dev.kampr.shared.push.PushCapability
import dev.kampr.shared.push.PushPermission
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.wire.PaneInfo
import kotlinx.coroutines.launch

private const val SNOOZE_MINUTES = 60

// Everything about notifications on this device, and — where they cannot work — what would make
// them work instead of a control that fails at the last step.
@Composable
fun NotificationsScreen(
    state: AppState,
    panes: List<PaneInfo>,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    val scope = rememberCoroutineScope()
    var server by remember { mutableStateOf<PushState?>(null) }
    var busy by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<String?>(null) }
    val capability = remember { state.push.capability() }
    val nodeClock = wallClockMillis() + state.clockOffsetMs

    suspend fun reload() {
        val target = state.endpoint ?: return
        server = PushApi(state.http, target).state()
    }

    LaunchedEffect(state.endpoint?.baseUrl) { reload() }

    fun act(run: suspend (PushApi) -> Unit) {
        if (busy) return
        val target = state.endpoint ?: return
        busy = true
        scope.launch {
            try {
                run(PushApi(state.http, target))
                server = PushApi(state.http, target).state()
            } finally {
                busy = false
            }
        }
    }

    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 20.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            BackAction("Back", onBack)
            KText("Notifications", tokens.type.screenTitle, tokens.color.text, Modifier.weight(1f).asHeading())
        }
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).widthIn(max = 620.dp)
                .padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            val blocker = blocker(capability, server)
            val notices = state.notices
            if (notices != null) {
                Surface(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(15.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Toggle(
                            notices.on,
                            "Notify on this computer",
                            "An agent that needs you, one that finished, and one asking your approval, while Kampr runs.",
                            notices::turn,
                        )
                        notices.shade.trouble?.let { KText(it, tokens.type.meta, tokens.color.blocked, Modifier.announce(it)) }
                        if (notices.shade.trays) {
                            Toggle(
                                notices.trays,
                                "Keep running when the window is closed",
                                "Kampr stays behind an icon in the tray, so it can still notify you.",
                                notices::tray,
                            )
                        }
                    }
                }
                Rules(server, panes, nodeClock, ::act)
            } else if (blocker != null) {
                Surface(Modifier.fillMaxWidth()) {
                    Column(
                        Modifier.padding(15.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        KText(blocker.first, tokens.type.bodyStrong, tokens.color.text)
                        KText(blocker.second, tokens.type.caption, tokens.color.dim)
                    }
                }
            } else {
                val subscribed = server?.subscribed == true
                Surface(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(15.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        KText(
                            if (subscribed) "This device is notified" else "Get told without watching",
                            tokens.type.bodyStrong,
                            tokens.color.text,
                        )
                        KText(
                            if (subscribed) {
                                "An agent that needs you wakes this device with its question. One that " +
                                    "finishes while you are away says so more quietly, in a notification of its own."
                            } else {
                                "A question comes with the notification, so you can decide before the app " +
                                    "opens — and a finished agent tells you rather than being found."
                            },
                            tokens.type.caption,
                            tokens.color.dim,
                        )
                        if (subscribed) {
                            QuietAction("Stop notifying this device", {
                                // Unsubscribing in the browser first, so a node that is unreachable
                                // cannot leave a live subscription this device no longer wants.
                                scope.launch {
                                    val endpoint = state.push.unsubscribe()
                                    if (endpoint != null) act { api -> api.unsubscribe(endpoint) } else reload()
                                }
                            }, Modifier.fillMaxWidth())
                        } else {
                            // Browsers only honour a permission request inside the gesture that
                            // started it, which is why this is a button and never an effect.
                            PrimaryAction("Turn on notifications", {
                                val key = server?.key ?: return@PrimaryAction
                                scope.launch {
                                    val enrolment = state.push.subscribe(key)
                                    if (enrolment == null) {
                                        note = "The browser did not grant permission."
                                        return@launch
                                    }
                                    act { api -> api.subscribe(enrolment) }
                                }
                            }, Modifier.fillMaxWidth())
                        }
                        note?.let { KText(it, tokens.type.meta, tokens.color.blocked, Modifier.announce(it)) }
                    }
                }

                Rules(server, panes, nodeClock, ::act)
            }
            Box(Modifier.padding(bottom = 18.dp))
        }
    }
}

@Composable
private fun Rules(server: PushState?, panes: List<PaneInfo>, nodeClock: Double, act: (suspend (PushApi) -> Unit) -> Unit) {
    val tokens = Kampr.tokens
    RuleRow(
        title = "Every agent",
        subtitle = "Mute or snooze the whole herd on this device — questions and finishes alike",
        rule = server?.rules?.firstOrNull { it.paneId == ALL_PANES },
        now = nodeClock,
        onMute = { muted -> act { it.rule(PushRule(ALL_PANES, muted = muted)) } },
        onSnooze = { act { it.rule(PushRule(ALL_PANES, snoozeUntil = snoozeUntil(nodeClock))) } },
    )
    val agents = panes.filter { it.agent != null }
    if (agents.isNotEmpty()) {
        LabelText(
            "Per agent",
            tokens.type.sectionLabel,
            tokens.color.dim,
            Modifier.padding(top = 6.dp),
        )
    }
    for (pane in agents) {
        RuleRow(
            title = paneTitle(pane),
            subtitle = pane.cwd ?: pane.id,
            rule = server?.rules?.firstOrNull { it.paneId == pane.id },
            now = nodeClock,
            onMute = { muted -> act { it.rule(PushRule(pane.id, muted = muted)) } },
            onSnooze = { act { it.rule(PushRule(pane.id, snoozeUntil = snoozeUntil(nodeClock))) } },
        )
    }
}

@Composable
private fun RuleRow(
    title: String,
    subtitle: String,
    rule: PushRule?,
    now: Double,
    onMute: (Boolean) -> Unit,
    onSnooze: () -> Unit,
) {
    val tokens = Kampr.tokens
    val muted = rule?.muted == true
    val snoozing = rule?.snoozeUntil?.let { it * 1000.0 > now } == true
    Surface(Modifier.fillMaxWidth()) {
        Row(
            Modifier.padding(horizontal = 15.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                KText(title, tokens.type.bodyStrong, tokens.color.text)
                KText(
                    when {
                        muted -> "Muted"
                        snoozing -> "Snoozed"
                        else -> subtitle
                    },
                    tokens.type.meta,
                    if (muted || snoozing) tokens.color.working else tokens.color.mute,
                )
            }
            Joined {
                if (!muted && !snoozing) {
                    QuietAction(
                        "Snooze ${SNOOZE_MINUTES}m",
                        onSnooze,
                        Modifier.widthIn(min = 96.dp),
                        label = "Snooze $title for $SNOOZE_MINUTES minutes",
                    )
                }
                QuietAction(
                    if (muted || snoozing) "Unmute" else "Mute",
                    { onMute(!muted && !snoozing) },
                    Modifier.widthIn(min = 84.dp),
                    label = if (muted || snoozing) "Unmute $title" else "Mute $title",
                )
            }
        }
    }
}

// The node filters a snooze on its own clock (`kampr-auth/src/push.rs`), so a deadline taken from
// the device's is wrong by exactly the skew, in whichever direction hurts.
private fun snoozeUntil(nodeClock: Double): Long = (nodeClock / 1000).toLong() + SNOOZE_MINUTES * 60L

// The single place that decides whether a subscribe control may exist at all. Each branch says
// what would unlock it rather than leaving the user to guess, which is the whole of findings §3.7
// applied to one screen.
private fun blocker(capability: PushCapability, server: PushState?): Pair<String, String>? = when {
    capability is PushCapability.NeedsHomeScreen -> Pair(
        "Add Kampr to your Home Screen first",
        "iOS grants notifications only to a Home Screen web app. Tap Share, then Add to Home " +
            "Screen, and open Kampr from the icon — notifications appear here once it is installed.",
    )

    capability is PushCapability.InsecureContext || server?.secureContext == false -> Pair(
        "This address cannot do notifications",
        "Notifications need a secure context, and plain HTTP on an IP address is not one. Point a " +
            "hostname at this machine and give it a certificate — the same step that unlocks passkeys.",
    )

    capability is PushCapability.NeedsDistributor -> Pair(
        "Install a UnifiedPush distributor",
        "Android has no push service that does not go through Google, so Kampr uses UnifiedPush: " +
            "a small app you install once and point wherever you like — ntfy is the usual choice, " +
            "and it can talk to your own ntfy server. Install one, then come back.",
    )

    capability is PushCapability.Unsupported -> Pair(
        "This build has no notification channel",
        "This computer has no notification service or tray that Kampr can reach, and this browser has " +
            "no push service.",
    )

    server == null -> Pair("Asking the node…", "Waiting for this node to say what it can do.")

    !server.available -> Pair(
        "This node is not sending notifications",
        "It has no VAPID key, or push is switched off in its configuration.",
    )

    capability is PushCapability.Ready && capability.permission == PushPermission.Denied -> Pair(
        "Notifications are blocked for this site",
        "The browser is refusing them. Allow notifications for this address in its site settings, " +
            "then come back.",
    )

    else -> null
}
