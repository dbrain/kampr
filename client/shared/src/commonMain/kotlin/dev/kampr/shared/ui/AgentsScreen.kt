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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.kampr.shared.net.AgentGrant
import dev.kampr.shared.net.AuditEntry
import dev.kampr.shared.net.GrantMode
import dev.kampr.shared.net.GrantRule
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.util.relativeSeconds
import dev.kampr.shared.util.relativeTime
import dev.kampr.shared.util.remainingSeconds
import dev.kampr.shared.wire.Approval
import dev.kampr.shared.wire.Decision
import dev.kampr.shared.wire.NodeInfo

// What the screen was handed, so a test can draw it without a node behind it. `grants` is null
// until the node has answered, and stays null when it refused.
class AgentsBoard(
    val grants: List<AgentGrant>?,
    val audit: Map<String, List<AuditEntry>>,
    val waiting: List<Approval>,
    val nodes: List<NodeInfo>,
    val failure: String? = null,
)

class AgentsActions(
    val onBack: () -> Unit,
    val onMode: (String, GrantMode) -> Unit,
    val onRemoveRule: (String, String) -> Unit,
    val onRevoke: (String) -> Unit,
    val onDecide: (String, Decision) -> Unit,
)

const val MCP_ADD = "claude mcp add --scope user kampr -- kampr mcp"

@Composable
fun AgentsScreen(board: AgentsBoard, now: Double, actions: AgentsActions, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val grants = board.grants
    val names = grants.orEmpty().map { it.device.name }.toSet()
    val strays = board.waiting.filter { it.grant !in names }
    Column(modifier.fillMaxSize().background(tokens.color.bg)) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 20.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            BackAction("Back", actions.onBack)
            KText("Agents", tokens.type.screenTitle, tokens.color.text, Modifier.weight(1f).asHeading())
        }
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).widthIn(max = 620.dp).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            board.failure?.let { KText(it, tokens.type.captionSmall, tokens.color.blocked, maxLines = 3) }
            for (approval in strays) {
                ApprovalNotice(approval, board.nodes, compact = true) { actions.onDecide(approval.id, it) }
            }
            when {
                grants == null -> if (board.failure == null) KText("Asking the node…", tokens.type.caption, tokens.color.mute)

                grants.isEmpty() -> NoGrants()

                else -> for (grant in grants) {
                    GrantCard(grant, board, now, actions)
                }
            }
            Box(Modifier.padding(bottom = 18.dp))
        }
    }
}

@Composable
private fun NoGrants() {
    val tokens = Kampr.tokens
    Surface(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 15.dp, vertical = 13.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            KText("No agent has been granted this herd yet.", tokens.type.bodyStrong, tokens.color.text, maxLines = 2)
            KText(
                "Install Kampr MCP into Claude from a machine's menu in the herd, or run this on the machine Claude is on:",
                tokens.type.captionSmall,
                tokens.color.dim,
                maxLines = 3,
            )
            KText(MCP_ADD, tokens.type.meta, tokens.color.text, maxLines = 2)
            KText("Claude asks for a grant the first time it uses Kampr, and it appears here.", tokens.type.captionSmall, tokens.color.mute, maxLines = 2)
        }
    }
}

@Composable
private fun GrantCard(grant: AgentGrant, board: AgentsBoard, now: Double, actions: AgentsActions) {
    val tokens = Kampr.tokens
    val device = grant.device
    var revoking by remember(device.id) { mutableStateOf(false) }
    Surface(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 15.dp, vertical = 13.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Badge(34.dp, 17.dp, KamprIcons.lock, tokens.color.accent, "Agent grant")
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    KText(device.name, tokens.type.bodyStrong, tokens.color.text)
                    KText(
                        listOfNotNull(device.lastSeenAt?.let { "seen ${relativeSeconds(it, now)}" }, device.origin).joinToString(" · ").ifEmpty { "never seen" },
                        tokens.type.meta,
                        tokens.color.mute,
                    )
                }
                if (!revoking) QuietAction("Revoke", { revoking = true }, Modifier.widthIn(min = 92.dp), label = "Revoke ${device.name} — it loses access to this herd")
            }
            if (revoking) {
                Row(horizontalArrangement = Arrangement.spacedBy(9.dp), verticalAlignment = Alignment.CenterVertically) {
                    KText("Its token stops working at once, and every call it makes is refused.", tokens.type.captionSmall, tokens.color.dim, Modifier.weight(1f), maxLines = 2)
                    Joined {
                        QuietAction("Keep", { revoking = false }, Modifier.widthIn(min = 84.dp), label = "Keep ${device.name}")
                        PrimaryAction(
                            "Revoke it",
                            {
                                revoking = false
                                actions.onRevoke(device.id)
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
            for (approval in board.waiting.filter { it.grant == device.name }) {
                ApprovalNotice(approval, board.nodes, compact = true) { actions.onDecide(approval.id, it) }
            }
            Section("How far it goes")
            for (mode in GrantMode.entries) {
                ModeRow(mode, mode.wire == grant.mode) { actions.onMode(device.id, mode) }
            }
            Section("Allowed for good")
            if (grant.rules.isEmpty()) KText("Nothing yet. Always on an ask adds one here.", tokens.type.captionSmall, tokens.color.mute, maxLines = 2)
            for (rule in grant.rules) {
                RuleRow(rule, board.nodes, now) { actions.onRemoveRule(device.id, rule.id) }
            }
            Section("Recent")
            val lines = board.audit[device.id]
            when {
                lines == null -> KText("—", tokens.type.captionSmall, tokens.color.mute)

                lines.isEmpty() -> KText("Nothing done yet.", tokens.type.captionSmall, tokens.color.mute)

                else -> for (entry in lines) {
                    KText(auditLine(entry, now), tokens.type.meta, if (entry.action == "refused") tokens.color.blocked else tokens.color.dim, maxLines = 1, overflow = ELIDE_MIDDLE)
                }
            }
        }
    }
}

@Composable
private fun Section(text: String) {
    val tokens = Kampr.tokens
    LabelText(text, tokens.type.caption.copy(fontWeight = tokens.label.weight, letterSpacing = tokens.label.tracking), tokens.color.mute, Modifier.padding(top = 4.dp))
}

@Composable
private fun ModeRow(mode: GrantMode, chosen: Boolean, onPick: () -> Unit) {
    val tokens = Kampr.tokens
    Row(
        Modifier
            .fillMaxWidth()
            .touchable()
            .action("${mode.title}. ${mode.line}", onPick, role = Role.RadioButton, selected = chosen)
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(11.dp),
    ) {
        Mark(if (chosen) tokens.color.accent else tokens.color.idle, if (chosen) MarkShape.Circle else MarkShape.Ring, 10.dp)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            KText(mode.title, tokens.type.bodyStrong, if (chosen) tokens.color.text else tokens.color.dim)
            KText(mode.line, tokens.type.captionSmall, tokens.color.mute, maxLines = 2)
        }
    }
}

fun ruleText(rule: GrantRule, nodes: List<NodeInfo>): String {
    val node = rule.node?.let { id -> nodes.firstOrNull { it.id == id }?.name ?: id } ?: "any machine"
    return when (rule.action) {
        "start" -> "Run in ${rule.cwd ?: "~"} on $node"
        "input" -> "Type into panes on $node"
        "manage" -> "Change ${rule.cwd ?: "things"} on $node"
        "read" -> "Read ${rule.cwd ?: "files"} on $node"
        "write" -> "Write ${rule.cwd ?: "files"} on $node"
        else -> "${rule.action} on $node"
    }
}

@Composable
private fun RuleRow(rule: GrantRule, nodes: List<NodeInfo>, now: Double, onRemove: () -> Unit) {
    val tokens = Kampr.tokens
    val text = ruleText(rule, nodes)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            KText(text, tokens.type.caption, tokens.color.text, maxLines = 2, overflow = ELIDE_MIDDLE)
            rule.expiresAt?.let { KText("for ${remainingSeconds(it, now)} more", tokens.type.micro, tokens.color.mute) }
        }
        GlyphAction(KamprIcons.cross, "Remove rule: $text", tokens.color.mute, POINTER_TOUCH, chip = 22.dp, onClick = onRemove)
    }
}

private fun auditLine(entry: AuditEntry, now: Double): String = listOfNotNull(
    relativeTime(entry.at, now),
    entry.action,
    entry.detail ?: entry.pane,
).joinToString(" · ")
