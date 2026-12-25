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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.DeviceRecord
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.relativeSeconds

@Composable
fun DevicesScreen(
    devices: List<DeviceRecord>,
    currentId: String?,
    now: Double,
    onBack: () -> Unit,
    onRevoke: (String) -> Unit,
    onRenew: (String) -> Unit,
    modifier: Modifier = Modifier,
    onSignOut: (() -> Unit)? = null,
) {
    val tokens = Kampr.tokens
    // Revoking is the one action here that cannot be undone from a phone, and a mistap is a trip
    // to a shell on the host to pair again.
    var confirming by remember { mutableStateOf<String?>(null) }
    val live = devices.filter { it.active }
    val expired = devices.filter { it.expired }
    Page("Devices", onBack, modifier) {
        if (live.isEmpty() && expired.isEmpty()) {
            PageNote("No devices reported by this node.")
        }
        for (device in live) {
            val current = device.id == currentId
            DeviceCard(
                device = device,
                now = now,
                tint = if (current) tokens.color.accent else tokens.color.dim,
                badgeLabel = "Paired device",
                trailing = {
                    if (current) {
                        KText("this device", tokens.type.captionSmall, tokens.color.mute, Modifier.named("This is the device you are using"))
                    } else {
                        QuietAction(
                            "Revoke",
                            { confirming = device.id },
                            Modifier.widthIn(min = 92.dp),
                            label = "Revoke ${device.name} — it loses access to this node",
                        )
                    }
                },
            ) {
                if (confirming == device.id) {
                    Row(horizontalArrangement = Arrangement.spacedBy(9.dp)) {
                        KText(
                            "It loses access within seconds, on any socket it already has open.",
                            tokens.type.captionSmall,
                            tokens.color.dim,
                            Modifier.weight(1f),
                            maxLines = 2,
                        )
                        Joined {
                            QuietAction("Keep", { confirming = null }, Modifier.widthIn(min = 84.dp), label = "Keep ${device.name}")
                            PrimaryAction(
                                "Revoke it",
                                {
                                    confirming = null
                                    onRevoke(device.id)
                                },
                                Modifier.widthIn(min = 96.dp),
                                tokens.type.buttonSmall,
                                10.dp,
                                label = "Revoke ${device.name} now",
                                danger = true,
                            )
                        }
                    }
                }
            }
        }
        if (onSignOut != null && live.any { it.id == currentId }) {
            SignOut(confirming == SIGN_OUT, { confirming = if (it) SIGN_OUT else null }, onSignOut)
        }
        if (expired.isNotEmpty()) {
            // Renew extends the token the device is already holding and not just the device
            // row (threat model §7.5), so this may promise access back rather than only a
            // term. Nothing here re-pairs: the phone keeps the token it has.
            PageNote(
                "Expired. A Tier-0 token runs out on purpose, and the node stopped honouring " +
                    "these when it did. Renew restores one for another term — no pairing again.",
                Modifier.padding(top = 8.dp),
            )
            for (device in expired) {
                DeviceCard(
                    device = device,
                    now = now,
                    tint = tokens.color.working,
                    badgeLabel = "Expired device",
                    trailing = {
                        QuietAction(
                            "Renew",
                            { onRenew(device.id) },
                            Modifier.widthIn(min = 92.dp),
                            label = "Renew ${device.name} — restores its access for another term",
                        )
                    },
                )
            }
        }
    }
}

private const val SIGN_OUT = "\u0000sign-out"

@Composable
private fun SignOut(asking: Boolean, onAsk: (Boolean) -> Unit, onSignOut: () -> Unit) {
    val tokens = Kampr.tokens
    if (!asking) {
        PageRow { QuietAction("Sign out", { onAsk(true) }, Modifier.widthIn(min = 92.dp), label = "Sign out of this node") }
        return
    }
    PageRow {
        Row(horizontalArrangement = Arrangement.spacedBy(9.dp), verticalAlignment = Alignment.CenterVertically) {
            KText(
                "This device forgets its token and the node revokes it. Coming back takes a pairing code or a passkey.",
                tokens.type.captionSmall,
                tokens.color.dim,
                Modifier.weight(1f),
                maxLines = 3,
            )
            Joined {
                QuietAction("Keep", { onAsk(false) }, Modifier.widthIn(min = 84.dp), label = "Stay signed in")
                PrimaryAction(
                    "Sign out",
                    {
                        onAsk(false)
                        onSignOut()
                    },
                    Modifier.widthIn(min = 96.dp),
                    tokens.type.buttonSmall,
                    10.dp,
                    label = "Sign out now",
                    danger = true,
                )
            }
        }
    }
}

@Composable
private fun DeviceCard(
    device: DeviceRecord,
    now: Double,
    tint: Color,
    badgeLabel: String,
    trailing: @Composable () -> Unit,
    footer: @Composable () -> Unit = {},
) {
    val tokens = Kampr.tokens
    PageRow {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            IconGlyph(KamprIcons.lock, 17.dp, tint, Modifier.named(badgeLabel))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                KText(device.name, tokens.type.bodyStrong, tokens.color.text)
                KText(facts(device, now), tokens.type.meta, tokens.color.mute, maxLines = 2)
            }
            trailing()
        }
        footer()
    }
}

private fun facts(device: DeviceRecord, now: Double): String = listOfNotNull(
    device.role,
    if (device.expired) {
        device.expiresAt?.let { "expired ${relativeSeconds(it, now)} ago" } ?: "expired"
    } else {
        device.lastSeenAt?.let { "seen ${relativeSeconds(it, now)}" }
    },
    device.origin,
).joinToString(" · ")
