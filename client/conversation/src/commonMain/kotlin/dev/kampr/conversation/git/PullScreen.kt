package dev.kampr.conversation.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.diff.ROOMY
import dev.kampr.conversation.files.FilesBar
import dev.kampr.shared.model.PullLook
import dev.kampr.shared.review.things
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.Breakpoint
import dev.kampr.shared.ui.CloseAction
import dev.kampr.shared.ui.CommandButton
import dev.kampr.shared.ui.FilesNav
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GlyphTarget
import dev.kampr.shared.ui.KText
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.LANDSCAPE_TOUCH
import dev.kampr.shared.ui.LocalLooking
import dev.kampr.shared.ui.LocalPaneIo
import dev.kampr.shared.ui.LocalRepoDesk
import dev.kampr.shared.ui.announce
import dev.kampr.shared.ui.rememberBranchPull
import dev.kampr.shared.util.httpsUrl
import dev.kampr.shared.wire.BranchPull

// What GitHub says of the branch (docs/37 §8), and what of it goes to the agent at work there.
@Composable
fun PullScreen(place: FilesPlace.Pull, nav: FilesNav, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    val desk = LocalRepoDesk.current
    val browser = LocalUriHandler.current
    val sends = !LocalPaneIo.current.readOnly
    val look = rememberBranchPull(place.of, LocalLooking.current.shown)
    val pull = look?.pull
    // As it was when the message was opened: what arrives while it is read is not in it.
    var asking by remember(place) { mutableStateOf<BranchPull?>(null) }
    var went by remember(place) { mutableStateOf<String?>(null) }
    val spots = rememberSpots(place, pull?.threads.orEmpty())

    BoxWithConstraints(modifier.fillMaxSize().background(tokens.color.bg)) {
        val breakpoint = if (maxWidth >= ROOMY) Breakpoint.Desktop else Breakpoint.Portrait
        Column(Modifier.fillMaxSize()) {
            FilesBar("Pull request", place.of.branch, nav) {
                pull?.url?.let(::httpsUrl)?.let { url ->
                    GlyphTarget(KamprIcons.open, "Open the pull request on GitHub", tokens.color.dim, { browser.openUri(url) }, target = LANDSCAPE_TOUCH, glyph = 15.dp)
                }
                GlyphTarget(KamprIcons.restart, "Ask GitHub again", tokens.color.dim, { desk.pulls.ask(place.of, fresh = true) }, target = LANDSCAPE_TOUCH, glyph = 15.dp, enabled = look?.waiting == false)
            }
            went?.let { name -> Said("Sent to $name") { CloseAction("Put the note away", { went = null }, target = LANDSCAPE_TOUCH) } }
            if (pull == null) {
                Nothing(look, place.of.branch)
                return@Column
            }
            look.failed?.let { KText("Not updated · $it", tokens.type.captionSmall, tokens.color.blocked, Modifier.padding(horizontal = 16.dp, vertical = 8.dp).announce("Not updated. $it"), maxLines = 3) }
            val picks = desk.picks.of(pull.url)
            PullPage(
                pull,
                picks.takeIf { sends },
                spots,
                onPick = { thing, on -> desk.picks.pick(pull.url, thing, on) },
                onSpot = { spot -> place.base?.let { nav.open(FilesPlace.Branch(place.nodeId, place.anchor, place.repo, it, spot)) } },
                Modifier.weight(1f),
            )
            if (!sends) return@Column
            val picked = pull.things().count(picks::has)
            val to = desk.reviewers(place.nodeId, place.repo).firstOrNull { it.here }
            Foot {
                Column(Modifier.weight(1f)) {
                    KText(if (picked == 0) "Nothing picked" else "${counted(picked, "thing")} picked", tokens.type.captionSmall, tokens.color.text)
                    KText(if (picked == 0) "Tick what an agent should see" else "You read the message before it goes", tokens.type.micro, tokens.color.mute)
                }
                if (picked > 0) CommandButton(to?.let { "Send to ${it.agent}…" } ?: "Send to…", { asking = pull }, primary = true, label = "Send ${counted(picked, "thing")} to ${to?.name ?: "an agent"}")
            }
        }
        asking?.let { read ->
            PullAsk(read, desk.picks.of(read.url), desk.reviewers(place.nodeId, place.repo), breakpoint, { desk.picks.note(read.url, it) }, { to, message ->
                desk.send(to.pane, message).also { left ->
                    if (left) {
                        desk.picks.sent(read)
                        went = to.name
                        asking = null
                    }
                }
            }) { asking = null }
        }
    }
}

@Composable
private fun Nothing(look: PullLook?, branch: String) {
    val tokens = Kampr.tokens
    val said = when {
        look == null -> "The Kampr this device is connected to is too old to read pull requests, or not connected."
        look.failed != null -> look.failed.orEmpty()
        look.told -> "$branch has no pull request."
        else -> "Asking GitHub…"
    }
    KText(said, tokens.type.captionSmall, tokens.color.dim, Modifier.padding(16.dp).announce(said), maxLines = 6)
}
