package dev.kampr.shared

import dev.kampr.shared.net.branchAttachmentId
import dev.kampr.shared.net.commitAttachmentId
import dev.kampr.shared.net.decodeRepo
import dev.kampr.shared.net.stagedAttachmentId
import dev.kampr.shared.net.unstagedAttachmentId
import dev.kampr.shared.wire.ApplyTo
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.GitOp
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.io.encoding.Base64
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private fun decoded(id: String) = Base64.UrlSafe.withPadding(Base64.PaddingOption.ABSENT).decode(id).decodeToString().split('\u001F')

class GitWireTest {
    @Test
    fun eachWriteIsTheFrameTheNodeReads() {
        val at = """"node":"N","root":"/r""""
        val frames = listOf(
            GitOp.Stage("N", "/r", listOf("a", "b c")) to """"op":"git.stage",$at,"paths":["a","b c"]""",
            GitOp.Unstage("N", "/r", listOf("a")) to """"op":"git.unstage",$at,"paths":["a"]""",
            GitOp.Discard("N", "/r", listOf("a")) to """"op":"git.discard",$at,"paths":["a"]""",
            GitOp.Apply("N", "/r", "p\n", ApplyTo.Index) to """"op":"git.apply",$at,"patch":"p\n","to":"index"""",
            GitOp.Apply("N", "/r", "p", ApplyTo.Worktree, reverse = true) to """"op":"git.apply",$at,"patch":"p","to":"worktree","reverse":true""",
            GitOp.Commit("N", "/r", "m") to """"op":"git.commit",$at,"message":"m"""",
            GitOp.Commit("N", "/r", "m", amend = true) to """"op":"git.commit",$at,"message":"m","amend":true""",
            GitOp.Switch("N", "/r", "b", create = true) to """"op":"git.switch",$at,"branch":"b","create":true""",
            GitOp.Fetch("N", "/r") to """"op":"git.fetch",$at""",
            GitOp.Pull("N", "/r") to """"op":"git.pull",$at""",
            GitOp.Push("N", "/r") to """"op":"git.push",$at""",
            GitOp.OpenPr("N", "/r", "t", "b", draft = true, base = "main") to """"op":"git.pr",$at,"title":"t","body":"b","draft":true,"base":"main"""",
        )
        for ((op, fields) in frames) assertEquals("""{"t":"manage",$fields,"rid":"r1"}""", Wire.encode(ClientMsg.Manage(op, "r1")))
    }

    @Test
    fun anAnswerCarriesTheCommitOrThePullRequest() {
        val committed = Wire.decode("""{"t":"managed","op":"git.commit","ok":true,"rid":"r1","sha":"abc"}""") as ServerMsg.Managed
        assertEquals("abc", committed.sha)
        val opened = Wire.decode("""{"t":"managed","op":"git.pr","ok":true,"url":"https://x.test/1"}""") as ServerMsg.Managed
        assertEquals("https://x.test/1", opened.url)
    }

    @Test
    fun aSummarySaysItsBranchesAndWhatItIsPartWayThrough() {
        val repo = assertNotNull(
            decodeRepo(
                """{"root":"/r","branch":"it","remote":true,"doing":"merge","base":"main","branches":[{"name":"it","current":true},{"name":"main","upstream":"origin/main"}],
                "pr":{"number":7,"url":"https://x.test/7","state":"OPEN","draft":true},"changes":[{"path":"a","abs":"/r/a","staged":"U","unstaged":"U","conflict":true}]}""".encodeToByteArray(),
            ),
        )
        assertEquals(listOf("it", "main"), repo.branches.map { it.name })
        assertEquals("merge", repo.doing)
        assertEquals("main", repo.base)
        assertEquals(7, repo.pr?.number)
        assertTrue(repo.changes.single().conflict && repo.remote)
        val before = assertNotNull(decodeRepo("""{"root":"/r"}""".encodeToByteArray()))
        assertNull(before.pr ?: before.base)
        assertTrue(before.branches.isEmpty() && !before.remote)
    }

    @Test
    fun ignoringWhitespaceIsAFieldAnOlderNodeNeverSees() {
        assertEquals(listOf("staged", "/r/a"), decoded(stagedAttachmentId("/r/a")))
        assertEquals(listOf("staged", "/r/a", "w"), decoded(stagedAttachmentId("/r/a", ignoreSpace = true)))
        assertEquals(listOf("unstaged", "/r/a", "w"), decoded(unstagedAttachmentId("/r/a", ignoreSpace = true)))
        assertEquals(listOf("commit", "/r", "abc"), decoded(commitAttachmentId("/r", "abc")))
        assertEquals(listOf("commit", "/r", "abc", "w"), decoded(commitAttachmentId("/r", "abc", ignoreSpace = true)))
        assertEquals(listOf("branch", "/r"), decoded(branchAttachmentId("/r")))
        assertEquals(listOf("branch", "/r", "w"), decoded(branchAttachmentId("/r", ignoreSpace = true)))
    }
}
