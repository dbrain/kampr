package dev.kampr.conversation.git

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import dev.kampr.conversation.files.text
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.net.branchAttachmentId
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.net.fileAttachmentId
import dev.kampr.shared.net.repoAttachmentId
import dev.kampr.shared.net.showAttachmentId
import dev.kampr.shared.net.stagedAttachmentId
import dev.kampr.shared.net.unstagedAttachmentId
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GitAnswer
import dev.kampr.shared.ui.LocalRepoDesk
import dev.kampr.shared.ui.NoRepoDesk
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.Reviewer
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.GitOp
import dev.kampr.shared.wire.PanePrefs

internal const val NODE = "01JNODE"
internal const val ROOT = "/home/u/dev/kampr"
internal val REPO = FilesPlace.Repo(NODE, "$NODE/w3:p2", ROOT)
internal val EVERY_OP = setOf(
    GitOp.STAGE, GitOp.UNSTAGE, GitOp.DISCARD, GitOp.APPLY, GitOp.COMMIT, GitOp.SWITCH, GitOp.FETCH, GitOp.PULL, GitOp.PUSH, GitOp.PR,
)

private fun change(path: String, x: String, y: String, more: String = "") = """{"path":"$path","abs":"$ROOT/$path","staged":"$x","unstaged":"$y"$more}"""

internal fun summary(changes: List<String> = CHANGES, more: String = "") = """{"root":"$ROOT","branch":"review-ui","head":"8a50ea5","upstream":"origin/review-ui","ahead":2,"behind":1,"remote":true,
"branches":[{"name":"review-ui","upstream":"origin/review-ui","current":true},{"name":"main","upstream":"origin/main"},{"name":"gate-pairing"}],
"changes":[${changes.joinToString(",")}],
"log":[{"sha":"8a50ea5aaaa","short":"8a50ea5","subject":"The question a shell never asked","author":"Danny","when":1730000000},{"sha":"77aa001bbbb","short":"77aa001","subject":"A list goes on when Enter is pressed","author":"Danny","when":1729990000}]$more}"""

internal val CHANGES = listOf(
    change("crates/kampr-core/src/wire.rs", "U", "U", ""","conflict":true"""),
    change("docs/33-git-and-review.md", "M", " "),
    change("crates/kampr-core/src/question.rs", "M", "M"),
    change("client/old.kt", " ", "D"),
    change("notes.txt", "?", "?"),
)

internal const val QUESTION = "crates/kampr-core/src/question.rs"

private fun patch(path: String, hunks: String) = "diff --git a/$path b/$path\nindex 1111111..2222222 100644\n--- a/$path\n+++ b/$path\n$hunks\n"

internal val EDITED = patch(
    QUESTION,
    """
    @@ -98,8 +98,9 @@ impl Question {
         pub fn secret(&self) -> bool {
    -        matches!(self.shape, Shape::Secret)
    +        matches!(self.shape, Shape::Secret | Shape::Screen)
         }
     
         /// Whether the command has the whole screen.
    -    pub fn owns_the_screen(&self) -> bool {
    +    pub fn owns_the_screen(&self, rows: usize) -> bool {
    +        // Its tail is not a prompt.
             self.screen
         }
    @@ -140,7 +141,7 @@ fn confirm(prompt: &str) -> Option<Shape> {
         let open = trimmed.rfind(close)?;
         let a = 1;
         let b = 2;
    -    let inside = "[y/n]";
    +    let inside = &trimmed[open + 1..];
         let c = 3;
         let d = 4;
         None
    """.trimIndent(),
)

private val STAGED = patch(QUESTION, "@@ -1,3 +1,4 @@\n //! Questions.\n+//! And their answers.\n \n use std::fmt;\n use std::io;")
private val DOC = patch("docs/33-git-and-review.md", "@@ -1,4 +1,4 @@\n # Git, and reviewing an agent's work\n \n-**Status: being built.**\n+**Status: built.**\n ")
private val GONE = patch("client/old.kt", "@@ -1,2 +0,0 @@\n-package old\n-val x = 1")
private val CONFLICT = "diff --cc crates/kampr-core/src/wire.rs\nindex 1,2..0\n--- a/crates/kampr-core/src/wire.rs\n+++ b/crates/kampr-core/src/wire.rs\n@@@ -1,1 -1,1 +1,5 @@@\n++<<<<<<< HEAD\n +let a = 1;\n++=======\n+ let a = 2;\n++>>>>>>> main\n"

internal const val SHA = "8a50ea5aaaa"
private val COMMITTED = patch("src/fold.rs", "@@ -40,4 +40,5 @@ fn fold() {\n let a = 1;\n-let b = 2;\n+let b = 3;\n+let c = 4;\n let d = 5;\n let e = 6;")

internal fun answers(): MutableMap<String, AttachmentBytes> = mutableMapOf(
    repoAttachmentId(ROOT) to text(summary()),
    unstagedAttachmentId("$ROOT/$QUESTION") to text(EDITED),
    stagedAttachmentId("$ROOT/$QUESTION") to text(STAGED),
    stagedAttachmentId("$ROOT/docs/33-git-and-review.md") to text(DOC),
    unstagedAttachmentId("$ROOT/client/old.kt") to text(GONE),
    unstagedAttachmentId("$ROOT/crates/kampr-core/src/wire.rs") to text(CONFLICT),
    fileAttachmentId("$ROOT/notes.txt") to text("First.\nSecond.\n"),
    fileAttachmentId("$ROOT/$QUESTION") to text((1..180).joinToString("\n") { "// line $it" }),
    showAttachmentId("$ROOT/$QUESTION", "HEAD") to text((1..179).joinToString("\n") { "// line $it" }),
    commitAttachmentId(ROOT, SHA) to text(
        "commit $SHA\nAuthor:     Danny\nCommitDate: today\n\n    The question a shell never asked\n\n    Because du is not a dialog.\n---\n a | 1 +\n\n$COMMITTED",
    ),
    branchAttachmentId(ROOT) to text(COMMITTED + patch("src/more.rs", "@@ -1,2 +1,3 @@\n use a;\n+use b;\n use c;")),
    showAttachmentId("$ROOT/src/fold.rs", SHA) to text((1..60).joinToString("\n") { "// fold $it" }),
)

internal class GitNode(val answers: MutableMap<String, AttachmentBytes> = answers(), override val readOnly: Boolean = false) : PaneIo {
    val asked = mutableListOf<String>()
    override fun send(msg: ClientMsg) = Unit
    override fun prefs(paneId: String): PanePrefs = PanePrefs()
    override suspend fun attachment(paneId: String, id: String): AttachmentBytes {
        asked += id
        return answers[id] ?: AttachmentBytes.Failed("no such attachment", missing = true)
    }
}

internal val CLAUDE = Reviewer("$NODE/w3:p2", "kampr — review", "claude", here = true, asking = false)
internal val CODEX = Reviewer("$NODE/w4:p1", "docs", "codex", here = false, asking = false)

internal class RecordingDesk(
    private val offered: Set<String> = EVERY_OP,
    private val agents: List<Reviewer> = listOf(CLAUDE, CODEX),
    private val connected: Boolean = true,
    private val answer: (GitOp) -> GitAnswer = { GitAnswer(ok = true, sha = "c0ffee12345") },
) : NoRepoDesk() {
    val ran = mutableListOf<GitOp>()
    val sent = mutableListOf<Pair<String, String>>()
    override fun offers(nodeId: String) = offered
    override suspend fun run(op: GitOp): GitAnswer {
        ran += op
        return answer(op)
    }
    override fun reviewers(nodeId: String, root: String) = agents
    override fun send(pane: String, message: String): Boolean {
        if (connected) sent += pane to message
        return connected
    }
}

@Composable
internal fun WithDesk(desk: RecordingDesk, content: @Composable () -> Unit) = CompositionLocalProvider(LocalRepoDesk provides desk, content = content)
