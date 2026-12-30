package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.PairingScanSurface
import dev.kampr.shared.net.SetupStatus
import dev.kampr.shared.net.pairingFrom
import dev.kampr.shared.net.pairingScanAvailable
import dev.kampr.shared.platform.LocalHardKeyboard
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.joinLink
import dev.kampr.shared.wire.NodeInfo
import dev.kampr.shared.wire.Security

private data class Rung(
    val icon: Icon,
    val title: String,
    val detail: String,
    val unlocks: List<String> = emptyList(),
    val lead: Boolean = false,
    val onClick: (() -> Unit)? = null,
)

private val unlockCopy = mapOf(
    "passkeys" to "unlocks passkeys",
    "push" to "notifications",
    "installable" to "install to home screen",
)

// A measure, not a window: a settings card read at 900 dp wide is one long line per sentence.
// The width a desktop has spare goes into a second column instead. `COLUMN_MAX` is shared with
// the herd, which measured the same number from the other end.
private val TWO_COLUMN_MIN = 760.dp
private val COLUMN_GAP = 4.dp

// The ladder is built from hello.security, never from the URL: a rung whose affordance cannot
// work on this node is absent rather than present-and-failing.
private fun ladderFor(
    security: Security,
    onPasskeys: (() -> Unit)?,
    onInstall: (() -> Unit)?,
): List<Rung> = buildList {
    // Offered only when the browser has actually deferred a prompt. `security.installable` alone
    // said yes at tier 0 with nothing behind it, which is the checklist promising a capability
    // the client did not have.
    if (onInstall != null) {
        add(
            Rung(
                KamprIcons.nodes,
                "Install to the home screen",
                "It opens without browser chrome, and on iOS it is the only way notifications work.",
                lead = true,
                onClick = onInstall,
            ),
        )
    }
    // `onPasskeys` is the effective answer: the socket may not be up yet, and `/api/node` says the
    // same thing without a token.
    val reachableByName = security.passkeys || onPasskeys != null
    if (reachableByName) {
        add(
            Rung(
                KamprIcons.lock,
                "Add a passkey",
                "This node is reachable at a name with a certificate, so WebAuthn works here.",
                lead = true,
                onClick = onPasskeys,
            ),
        )
    } else {
        add(
            Rung(
                KamprIcons.lock,
                "A hostname and certificate",
                "Point your reverse proxy at this port. Nginx Proxy Manager, Caddy, Traefik — anything.",
                security.unlocks.mapNotNull(unlockCopy::get),
                lead = true,
            ),
        )
    }
    // Whether this node is reachable from outside the house is a deployment posture nothing on
    // the wire can detect — `security.tier` is `u8::from(passkeys)` and carries 0 or 1 — so this
    // rung is offered while the origin is still an address and retired once it is a name.
    if (!reachableByName) {
        add(
            Rung(
                KamprIcons.globe,
                "Reach it from anywhere",
                "Tailscale, or your own domain. Kampr does not care which — it never assumes a tailnet.",
            ),
        )
    }
    add(
        Rung(
            KamprIcons.nodes,
            "Add another machine",
            "Run Kampr there, paste one join code. It dials out, so it needs no open port.",
        ),
    )
}

@Composable
fun SetupScreen(
    status: SetupStatus?,
    security: Security,
    running: Boolean,
    endpoint: Endpoint?,
    nodes: List<NodeInfo>,
    pairingCode: String?,
    pairingError: String?,
    onConnect: (Endpoint) -> Unit,
    onPairingCode: () -> Unit,
    onDevices: () -> Unit,
    onAppearance: () -> Unit,
    onNotifications: () -> Unit,
    onKeyboard: () -> Unit = {},
    onAgents: (() -> Unit)? = null,
    onPulls: (() -> Unit)? = null,
    onAutomations: (() -> Unit)? = null,
    confirmRisky: Boolean = false,
    onConfirmRisky: ((Boolean) -> Unit)? = null,
    onPasskeys: (() -> Unit)? = null,
    onPasskeySignIn: ((Endpoint) -> Unit)? = null,
    onInstall: (() -> Unit)? = null,
    recentAddresses: List<String> = emptyList(),
    offeredCode: String? = null,
    wide: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val tokens = Kampr.tokens
    var scanning by remember { mutableStateOf(false) }
    // What the camera read, kept so a refused enrolment leaves the address and the code on screen
    // to be corrected rather than retyped from memory.
    var scanned by remember { mutableStateOf<Endpoint?>(null) }
    Box(Modifier.fillMaxSize()) {
        BoxWithConstraints(modifier.fillMaxSize().background(tokens.color.bg)) {
            // A desktop window is wide enough for two columns of readable measure; the phone
            // layouts, and a desktop one sharing its window with the sidebar and a narrow pane,
            // are not, and get the single column they had.
            val twoColumn = wide && maxWidth >= TWO_COLUMN_MIN
            // Weights split the window; a measure does not want the window. On an ultrawide the
            // two halves put one 520 dp card against the left edge and the other a thousand dp
            // away, so the pair is sized to the measure and set down in the middle instead.
            val column = columnWidth(maxWidth, COLUMN_GAP, 2)
            val band = column * 2 + COLUMN_GAP
            Column(Modifier.fillMaxSize()) {
                PageBar(if (running) "Settings" else "Point Kampr at a node.") { Standing(running) }
                Column(
                    Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    if (twoColumn) {
                        Row(Modifier.width(band), horizontalArrangement = Arrangement.spacedBy(COLUMN_GAP)) {
                            Column(Modifier.width(column)) {
                                Intro(running)
                                NodeBlock(
                                    status, security, running, endpoint, pairingCode, pairingError,
                                    scanned, offeredCode, recentAddresses, wide,
                                    onConnect, onPairingCode, onPasskeySignIn,
                                    onScan = { scanning = true },
                                )
                                LadderBlock(security, onPasskeys, onInstall)
                            }
                            Column(Modifier.width(column)) {
                                MachinesBlock(nodes)
                                DeviceBlock(status, security, onDevices, onAgents, onPulls, onAutomations, onAppearance, onNotifications, onKeyboard, confirmRisky, onConfirmRisky)
                            }
                        }
                    } else {
                        Intro(running)
                        NodeBlock(
                            status, security, running, endpoint, pairingCode, pairingError,
                            scanned, offeredCode, recentAddresses, wide,
                            onConnect, onPairingCode, onPasskeySignIn,
                            onScan = { scanning = true },
                        )
                        LadderBlock(security, onPasskeys, onInstall)
                        MachinesBlock(nodes)
                        DeviceBlock(status, security, onDevices, onAgents, onPulls, onAutomations, onAppearance, onNotifications, onKeyboard, confirmRisky, onConfirmRisky)
                    }
                    Box(Modifier.size(18.dp))
                }
            }
        }
        // Over everything, because a camera preview inside a scrolling column is a viewfinder
        // somebody has to keep in shot while they scroll.
        if (scanning) {
            // A window of its own, not a layer inside this screen: a viewfinder with the app's own
            // tab bar under it is a camera somebody is expected to navigate away from mid-aim, and
            // the system back gesture has to cancel the scan rather than leave the screen behind it.
            Dialog(
                onDismissRequest = { scanning = false },
                properties = DialogProperties(usePlatformDefaultWidth = false),
            ) {
                PairingScanSurface(
                    onScanned = { text ->
                        scanning = false
                        pairingFrom(text)?.let {
                            scanned = it
                            onConnect(it)
                        }
                    },
                    onClose = { scanning = false },
                )
            }
        }
    }
}

@Composable
private fun Standing(running: Boolean) {
    val tokens = Kampr.tokens
    Row(
        Modifier.padding(end = 12.dp).announce(if (running) "This node is running" else "This node is not reachable"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Mark(
            if (running) tokens.color.done else tokens.color.blocked,
            if (running) MarkShape.Bar else MarkShape.Square,
            8.dp,
        )
        LabelText(if (running) "Running" else "Not reachable", tokens.type.captionSmall, tokens.color.dim)
    }
}

@Composable
private fun Intro(running: Boolean) {
    val tokens = Kampr.tokens
    Column(
        Modifier.widthIn(max = COLUMN_MAX).fillMaxWidth().ruled().padding(horizontal = PAGE_EDGE, vertical = 13.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        if (running) KText("You're already in.", tokens.type.bodyStrong, tokens.color.text, Modifier.asHeading())
        KText(
            "Nothing to configure. Everything below is optional, and each one says what it buys you.",
            tokens.type.caption,
            tokens.color.dim,
            maxLines = 3,
        )
    }
}

@Composable
private fun Block(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.widthIn(max = COLUMN_MAX), content = content)
}

@Composable
private fun NodeBlock(
    status: SetupStatus?,
    security: Security,
    running: Boolean,
    endpoint: Endpoint?,
    pairingCode: String?,
    pairingError: String?,
    scanned: Endpoint?,
    offeredCode: String?,
    recentAddresses: List<String>,
    wide: Boolean,
    onConnect: (Endpoint) -> Unit,
    onPairingCode: () -> Unit,
    onPasskeySignIn: ((Endpoint) -> Unit)?,
    onScan: () -> Unit,
) {
    val tokens = Kampr.tokens
    Block {
        if (!running || pairingError != null) {
            ConnectPanel(
                scanned ?: endpoint,
                pairingError,
                onConnect,
                onPasskeySignIn,
                recentAddresses,
                scanned?.token ?: offeredCode,
                onScan = onScan.takeIf { pairingScanAvailable },
            )
        }
        PageRow {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(11.dp),
            ) {
                PairingMark()
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    KText(
                        status?.address ?: endpoint?.baseUrl ?: "no node yet",
                        tokens.type.meta.copy(fontSize = tokens.type.cardTitle.fontSize),
                        tokens.color.text,
                        maxLines = 2,
                    )
                    KText(
                        pairingCode?.let { "pair with $it" }
                            ?: "type this address on the other device",
                        tokens.type.captionSmall,
                        if (pairingCode != null) tokens.color.done else tokens.color.mute,
                    )
                }
                if (running) {
                    QuietAction(
                        if (pairingCode != null) "New code" else "Pair a device",
                        onPairingCode,
                        Modifier.widthIn(min = 104.dp),
                        label = "Print a pairing code another device can redeem",
                    )
                }
            }
            // The QR is for the *other* device: this one already has the address in
            // its own address bar. A phone-width portrait layout is that other device,
            // so it gets the code as text and no picture of where it already is.
            val origin = status?.address ?: endpoint?.baseUrl
            if (wide && origin != null) {
                PairingQr(joinLink(origin, pairingCode), pairingCode != null)
            }
            // A code this device asked for is armed by construction, unlike one
            // printed at a console — which is the whole reason this is worth having.
            if (pairingCode != null) {
                KText(
                    "Good for ten minutes and one device. It works as it stands: " +
                        "you asked for it from a device that is already trusted.",
                    tokens.type.captionSmall,
                    tokens.color.dim,
                    maxLines = 3,
                )
            }
            if (security.unencryptedBanner) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .announce(
                            "Warning: plain HTTP on your LAN. Fine to try; add a " +
                                "certificate before you leave it running.",
                        ),
                    horizontalArrangement = Arrangement.spacedBy(9.dp),
                ) {
                    IconGlyph(KamprIcons.warning, 14.dp, tokens.color.blocked)
                    KText(
                        "Plain HTTP on your LAN. Fine to try; add a certificate before you leave it running.",
                        tokens.type.captionSmall,
                        tokens.color.dim,
                        maxLines = 3,
                    )
                }
            }
        }
    }
}

@Composable
private fun LadderBlock(security: Security, onPasskeys: (() -> Unit)?, onInstall: (() -> Unit)?) {
    Block {
        PageSection("Optional, in any order")
        for (rung in ladderFor(security, onPasskeys, onInstall)) RungCard(rung)
    }
}

@Composable
private fun MachinesBlock(nodes: List<NodeInfo>) {
    val tokens = Kampr.tokens
    Block {
        PageSection("Machines in this herd")
        if (nodes.isEmpty()) {
            PageNote("No machines yet. `kampr mesh invite` on this one, `kampr mesh join` on the other.")
        }
        for (machine in nodes) MachineCard(machine)
    }
}

@Composable
private fun DeviceBlock(
    status: SetupStatus?,
    security: Security,
    onDevices: () -> Unit,
    onAgents: (() -> Unit)?,
    onPulls: (() -> Unit)?,
    onAutomations: (() -> Unit)?,
    onAppearance: () -> Unit,
    onNotifications: () -> Unit,
    onKeyboard: () -> Unit,
    confirmRisky: Boolean,
    onConfirmRisky: ((Boolean) -> Unit)?,
) {
    Block {
        PageSection("This device")
        NavRow(
            KamprIcons.lock,
            "Devices",
            status?.let { "${it.devices} paired · tier ${security.tier}" } ?: "tier ${security.tier}",
            "Devices paired with this node",
            onDevices,
        )
        if (onAgents != null) {
            NavRow(KamprIcons.fleet, "Agents", "What Claude may do here, and what it has asked", "Agents — what Claude may do on this herd", onAgents)
        }
        if (onPulls != null) {
            NavRow(KamprIcons.branch, "Pull requests", "Yours, and the ones waiting on you", "Pull requests — yours, and the ones waiting on you", onPulls)
        }
        if (onAutomations != null) {
            NavRow(KamprIcons.bolt, "Automations", "When something happens, do something about it", "Automations — what starts by itself", onAutomations)
        }
        NavRow(KamprIcons.gear, "Appearance", "Four skins, light or dark ground, terminal font", "Appearance — themes, ground and terminal font", onAppearance)
        if (LocalHardKeyboard.current) {
            NavRow(KamprIcons.pencil, "Keyboard", "Every command, and the key it is on", "Keyboard — commands and their keys", onKeyboard)
        }
        // Hidden where it cannot work, rather than present and failing at the last step: push
        // needs a secure context and `hello.security` is what says whether this origin is one.
        if (security.push) {
            NavRow(KamprIcons.blockedAgent, "Notifications", "Be told when an agent needs you, or finishes", "Notifications on this device", onNotifications)
        }
        onConfirmRisky?.let { onChange ->
            PageRow {
                Toggle(
                    on = confirmRisky,
                    title = "Check destructive commands",
                    detail = "Holds Enter on rm -rf, sudo, force-push in shell panes. A pane's zoom sheet can override it.",
                    onChange = onChange,
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RungCard(rung: Rung) {
    val tokens = Kampr.tokens
    val clickable = rung.onClick?.let { Modifier.touchable().action(rung.title, it) } ?: Modifier
    PageRow(clickable) {
        Row(horizontalArrangement = Arrangement.spacedBy(13.dp)) {
            IconGlyph(rung.icon, 17.dp, if (rung.lead) tokens.color.accent else tokens.color.dim, Modifier.padding(top = 1.dp))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                KText(rung.title, tokens.type.bodyStrong, tokens.color.text)
                KText(rung.detail, tokens.type.captionSmall, tokens.color.dim, maxLines = 3)
                if (rung.unlocks.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                        verticalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        for (chip in rung.unlocks) {
                            Pill(background = tokens.color.surface2, horizontal = 8.dp, vertical = 3.dp) {
                                KText(chip, tokens.type.micro, tokens.color.done)
                            }
                        }
                    }
                }
            }
            if (rung.onClick != null) {
                IconGlyph(KamprIcons.chevronRight, 13.dp, tokens.color.mute, Modifier.padding(top = 4.dp))
            }
        }
    }
}

@Composable
private fun MachineCard(node: NodeInfo) {
    val tokens = Kampr.tokens
    val facts = nodeFacts(node)
    PageRow {
        Row(
            Modifier
                // Spoken as one sentence, like every other status row: a name, then the facts
                // about it. Not announced — a herd of forty machines announcing a daily release
                // check is chatter, and the operator came to this screen to read it.
                .named((listOf(node.name) + nodeFacts(node, withStatus = true)).joinToString(", ")),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Mark(
                if (node.isServing) tokens.color.done else tokens.color.blocked,
                if (node.isServing) MarkShape.Bar else MarkShape.Ring,
                9.dp,
            )
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                KText(node.name, tokens.type.bodyStrong, tokens.color.text)
                // Version skew across a herd is invisible unless somebody prints it, and a herd
                // is exactly where two releases meet.
                KText(
                    facts.joinToString(" · "),
                    tokens.type.meta,
                    tokens.color.mute,
                    maxLines = 2,
                )
            }
        }
    }
}

@Composable
private fun PairingMark() {
    val tokens = Kampr.tokens
    val shape = RoundedCornerShape(tokens.radii.md)
    val cells = listOf(
        listOf(true, true, false, true),
        listOf(true, false, true, false),
        listOf(false, true, true, true),
        listOf(true, true, false, true),
    )
    Column(
        Modifier
            .size(44.dp)
            .named("Pairing code block")
            .background(tokens.color.raise, shape)
            .edge(tokens.card, shape)
            .padding(6.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        for (row in cells) {
            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                for (on in row) {
                    Box(
                        Modifier
                            .weight(1f)
                            .fillMaxSize()
                            .background(if (on) tokens.color.text else tokens.color.raise),
                    )
                }
            }
        }
    }
}
