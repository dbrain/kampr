package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.Composable
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.endpointFrom
import dev.kampr.shared.net.pairingCodeComplete
import dev.kampr.shared.theme.Kampr

// An address is a URL and a pairing code is upper-case ASCII off a screen. Autocorrect on either
// is a phone quietly editing a credential.
private val ADDRESS_KEYS = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false)

private val CODE_KEYS = KeyboardOptions(
    capitalization = KeyboardCapitalization.Characters,
    autoCorrectEnabled = false,
    keyboardType = KeyboardType.Ascii,
)

// Without this the app can only reach whatever `defaultEndpoint()` derived, which on an installed
// app is nothing at all — no real phone can pair.
@Composable
fun ConnectPanel(
    current: Endpoint?,
    error: String?,
    onConnect: (Endpoint) -> Unit,
    onPasskey: ((Endpoint) -> Unit)? = null,
    recent: List<String> = emptyList(),
    offeredCode: String? = null,
    onScan: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    val address = rememberSaveable(current?.baseUrl, saver = TextFieldState.Saver) { TextFieldState(current?.baseUrl.orEmpty()) }
    // Deliberately empty rather than pre-filled with the stored token: a blank code means "keep
    // the enrolment I already have", which is what editing the address alone must not throw away.
    // A code carried in on a scanned link is the one exception — it is what the scan was for.
    val code = rememberSaveable(offeredCode, saver = TextFieldState.Saver) { TextFieldState(offeredCode.orEmpty()) }

    // The field shows only the origin of an unlock link, so the secret is carried over for as
    // long as the address still names the node it was given for.
    val aimed = {
        endpointFrom(address.text.toString(), code.text.toString())?.let { typed ->
            val held = current?.gate.takeIf { typed.gate == null && typed.baseUrl == current?.baseUrl }
            if (held != null) typed.copy(gate = held) else typed
        }
    }
    val target = aimed()
    val dial = {
        aimed()?.let(onConnect)
        Unit
    }

    Surface(modifier.fillMaxWidth()) {
        Column(
            Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            LabelText("Point Kampr at a node", tokens.type.captionSmall, tokens.color.mute)
            KText(
                "The address the node printed when you ran `kampr init` — the machine's own name " +
                    "or LAN address, and port 8790 unless you changed it.",
                tokens.type.captionSmall,
                tokens.color.dim,
                maxLines = 3,
            )
            KField(
                "192.168.1.24:8790",
                address,
                label = "Node address",
                keyboard = ADDRESS_KEYS,
                onSubmit = { dial() },
            )
            // The scheme is inferred from the shape of the host, so it is printed back rather
            // than applied silently: a wrong guess has to be one the operator can see.
            if (target != null && target.baseUrl != address.text.toString().trim()) {
                KText("Connects to ${target.baseUrl}", tokens.type.meta, tokens.color.mute)
            }
            if (target?.gate != null) {
                KText("Through its gate: this device holds the unlock link's secret", tokens.type.meta, tokens.color.mute)
            }
            RecentAddresses(recent) { address.setTextAndPlaceCursorAtEnd(it) }
            // The code is eight characters and the node is what fixed the number, so a field
            // holding a whole one has nothing left to ask: it dials. Edge-triggered on the edit,
            // never on the value — a complete code that arrived off the camera is armed, not
            // spent, and that is still the operator's tap to make.
            KField(
                "Pairing code",
                code,
                label = "Pairing code, only when pairing",
                keyboard = CODE_KEYS,
                onSubmit = { dial() },
            )
            OnTyped(code) { was, now -> if (!pairingCodeComplete(was) && pairingCodeComplete(now)) dial() }
            if (error != null) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .background(tokens.color.blockedBg, RoundedCornerShape(tokens.radii.sm))
                        .announce(error, urgent = true)
                        .padding(horizontal = 11.dp, vertical = 9.dp),
                    horizontalArrangement = Arrangement.spacedBy(9.dp),
                ) {
                    IconGlyph(KamprIcons.warning, 14.dp, tokens.color.blocked)
                    KText(error, tokens.type.captionSmall, tokens.color.text, maxLines = 4)
                }
            }
            // The camera is offered above the buttons rather than instead of them: a phone whose
            // owner refuses the camera has to be able to finish here, by typing.
            if (onScan != null) {
                QuietAction(
                    "Scan a pairing code",
                    onScan,
                    Modifier.fillMaxWidth(),
                    tokens.type.button,
                    vertical = 12.dp,
                    label = "Scan a pairing code with the camera",
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(9.dp)) {
                // The only enrolment path that does not need somebody at the console: a pairing
                // code printed there is inert until it is armed there.
                if (onPasskey != null) {
                    QuietAction(
                        "Use a passkey",
                        { aimed()?.let { onPasskey(it.copy(token = null)) } },
                        Modifier.weight(1f),
                        tokens.type.button,
                        vertical = 12.dp,
                        enabled = target != null,
                        label = "Sign in to this node with a passkey",
                    )
                }
                PrimaryAction(
                    "Connect",
                    dial,
                    Modifier.weight(1f),
                    tokens.type.button,
                    12.dp,
                    enabled = target != null,
                    label = "Connect to this node",
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RecentAddresses(recent: List<String>, onPick: (String) -> Unit) {
    if (recent.isEmpty()) return
    val tokens = Kampr.tokens
    Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
        LabelText("Used before", tokens.type.micro, tokens.color.mute)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            for (url in recent) {
                Chip(url, false, { onPick(url) }, quiet = true, label = "Use $url")
            }
        }
    }
}
