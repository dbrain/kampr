package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.net.AgentGrant
import dev.kampr.shared.net.AgentsApi
import dev.kampr.shared.net.AuditEntry
import dev.kampr.shared.net.AuthApi
import dev.kampr.shared.net.Endpoint
import dev.kampr.shared.net.createHttpClient
import dev.kampr.shared.wire.NodeInfo
import kotlinx.coroutines.launch

private suspend fun <T> Endpoint.agents(block: suspend (AgentsApi) -> T): T {
    val client = createHttpClient()
    return try {
        block(AgentsApi(client, this))
    } finally {
        client.close()
    }
}

// Fetched while the screen is up and again after every change made from it, and when an
// `approvals` frame lands: an Always on an ask writes a rule the grant list has not seen.
@Composable
internal fun AgentsRoute(state: AppState, nodes: List<NodeInfo>, now: Double) {
    val scope = rememberCoroutineScope()
    val approvals by state.store.approvals.collectAsState()
    val status by state.store.status.collectAsState()
    var grants by remember { mutableStateOf<List<AgentGrant>?>(null) }
    var audit by remember { mutableStateOf<Map<String, List<AuditEntry>>>(emptyMap()) }
    var failure by remember { mutableStateOf<String?>(null) }
    var refresh by remember { mutableStateOf(0) }
    val target = state.endpoint
    LaunchedEffect(target?.baseUrl, status is ConnectionStatus.Live, refresh, approvals) {
        val endpoint = target ?: return@LaunchedEffect
        val fetched = endpoint.agents { api ->
            api.grants()?.let { list -> list to list.associate { it.device.id to api.audit(it.device.id).orEmpty() } }
        }
        if (fetched == null) {
            failure = "This node would not list its agent grants. Only a full device may see them."
        } else {
            failure = null
            grants = fetched.first
            audit = fetched.second
        }
    }
    fun change(refused: String, call: suspend (Endpoint) -> Boolean) {
        val endpoint = target ?: return
        scope.launch {
            if (!call(endpoint)) failure = refused
            refresh++
        }
    }
    AgentsScreen(
        AgentsBoard(grants, audit, state.approvalsWaiting(now), nodes, failure),
        now,
        AgentsActions(
            onBack = { state.go(Screen.Setup) },
            onMode = { device, mode -> change("That mode was not saved.") { it.agents { api -> api.setMode(device, mode) } } },
            onRemoveRule = { device, rule -> change("That rule was not removed.") { it.agents { api -> api.removeRule(device, rule) } } },
            onRevoke = { device ->
                change("That grant was not revoked.") {
                    val client = createHttpClient()
                    try {
                        AuthApi(client, it).revoke(device)
                    } finally {
                        client.close()
                    }
                }
            },
            onDecide = state::decide,
        ),
    )
}
