package dev.kampr.shared

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SkikoComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.ConnectionStatus
import dev.kampr.shared.model.Fold
import dev.kampr.shared.model.Folds
import dev.kampr.shared.model.Herd
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.ui.HerdPortrait
import dev.kampr.shared.ui.HerdSidebar
import dev.kampr.shared.ui.LocalManage
import dev.kampr.shared.ui.ManageIo
import dev.kampr.shared.ui.MenuAnchor
import dev.kampr.shared.wire.ResumeRecord
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertTrue

private const val NOW = 1_796_000_000L
private const val BOX = "01JBOX"

private val HERD: Herd = (
    Wire.decode(
        """{"t":"herd","nodes":[{"id":"$BOX","name":"comingclean","kind":"local","online":true,"native":true,"resume":true}],"panes":[
        {"id":"$BOX/n:a","node_id":"$BOX","provider":"native","label":"deploy","cwd":"/home/u/infra","agent_status":"idle"},
        {"id":"$BOX/n:b","node_id":"$BOX","provider":"native","label":"cargo","cwd":"/home/u/dev/kampr","agent_status":"working"}]}""",
    ) as ServerMsg.Herd
    ).let { Herd(it.nodes, it.panes, known = true) }

private val RECORDS = listOf(
    ResumeRecord("a/1", "notes", listOf("/usr/bin/nvim", "-S", "notes.vim"), "/home/u/notes"),
    ResumeRecord("b/shell", "build box", listOf("/usr/bin/zsh", "-l"), "/home/u/dev/kampr", true, NOW - 3 * 3600, "My API"),
    ResumeRecord(
        "c/2",
        null,
        listOf("cargo", "test", "-p", "kampr-native", "--", "shells::what_is_kept_is_private", "resume::auto", "--nocapture"),
        "/home/u/dev/kampr",
    ),
    ResumeRecord("d/3", "logs", listOf("sh", "-c", "tail -f log; $(reboot)"), "/var/log"),
    ResumeRecord("e/shell", null, listOf("/usr/bin/zsh", "-l"), "/home/u", true, NOW - 26 * 3600),
    ResumeRecord("f/4", null, listOf("htop"), null),
    ResumeRecord("g/5", "psql", listOf("psql", "-h", "db.internal", "orders"), "/home/u/dev/api"),
    ResumeRecord("h/shell", "a shell somebody gave a very long name to", listOf("bash"), "/home/u/a/much/longer/path/than/fits", true, NOW - 60, "Release"),
)

private class Keeping(private val records: List<ResumeRecord>) : ManageIo {
    override val enabled = true
    override fun openNew(paneId: String?) = Unit
    override fun openActions(paneId: String) = Unit
    override fun openMenu(paneId: String, at: MenuAnchor?) = Unit
    override fun resumable(nodeId: String): List<ResumeRecord> = records
}

// The resume list at each size it comes in, on a phone and beside a desk.
@OptIn(ExperimentalTestApi::class)
class ResumeListArtboardTest {
    private fun board(name: String, records: List<ResumeRecord>, folds: Folds = Folds(), act: SkikoComposeUiTest.() -> Unit = {}) {
        for (ground in Ground.entries) {
            for (frame in listOf(Frame.Portrait, Frame.Desktop)) {
                val file = shoot("resume-list-$name", frame, ground, act) { Herd(it, Keeping(records), folds) }
                assertTrue(file.length() > 0)
            }
        }
    }

    @Composable
    private fun Herd(frame: Frame, manage: ManageIo, folds: Folds) = CompositionLocalProvider(LocalManage provides manage) {
        val now = NOW * 1000.0
        val live = ConnectionStatus.Live("full")
        if (frame == Frame.Portrait) {
            HerdPortrait(HERD, live, { now }, { 12.0 }, emptyList(), {}, null, folds = folds)
        } else {
            Box(Modifier.size(296.dp, 800.dp)) {
                HerdSidebar(HERD, live, { now }, { 12.0 }, emptyList(), null, "desk", "full access", {}, {}, folds = folds)
            }
        }
    }

    @Test
    fun one() = board("1", RECORDS.take(1))

    @Test
    fun three() = board("3", RECORDS.take(3))

    @Test
    fun eight() = board("8", RECORDS)

    @Test
    fun everyOne() = board("8-all", RECORDS) { tap("Show 5 more") }

    @Test
    fun folded() = board("folded", RECORDS, Folds().with(BOX, Fold.Resume, false))

    @Test
    fun read() = board("read", RECORDS) { tap("cargo, in") }

    @Test
    fun sure() = board("sure", RECORDS) { tap("Dismiss all on") }
}
