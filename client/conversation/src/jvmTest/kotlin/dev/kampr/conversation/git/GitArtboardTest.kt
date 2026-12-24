package dev.kampr.conversation.git

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.test.waitUntilAtLeastOneExists
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.DESKTOP
import dev.kampr.conversation.PORTRAIT
import dev.kampr.conversation.files.FilesHost
import dev.kampr.conversation.files.Stack
import dev.kampr.conversation.files.Stage
import dev.kampr.conversation.withScene
import dev.kampr.shared.review.ReviewComment
import dev.kampr.shared.review.ReviewKey
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.GitAnswer
import dev.kampr.shared.ui.LocalPaneIo
import org.jetbrains.skia.Image
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

@OptIn(ExperimentalTestApi::class)
class GitArtboardTest {
    private fun board(name: String, size: Pair<Dp, Dp>, place: FilesPlace, ground: Ground) {
        val file = File("build/artboards/git-$name-${ground.name.lowercase()}.png")
        val desk = RecordingDesk()
        desk.reviews.write(
            ReviewKey(NODE, ROOT, "review-ui"),
            ReviewComment("c1", QUESTION, ReviewSide.New, 104, 104, listOf("        // Its tail is not a prompt."), "Say why the tail of a full screen is never a prompt, or drop this and let the test say it."),
        )
        val scale = if (size == PORTRAIT) TypeScale.Phone else TypeScale.Desk
        withScene(size.first, size.second, SoftTheme, scale, ground, {
            CompositionLocalProvider(LocalPaneIo provides GitNode()) { WithDesk(desk) { FilesHost(place, Stack(place), Modifier.fillMaxSize()) } }
        }) { scene: ImageComposeScene ->
            repeat(12) {
                scene.render(it * 50_000_000L)
                Thread.sleep(40)
            }
            file.parentFile.mkdirs()
            file.writeBytes(requireNotNull(scene.render(700_000_000L).encodeToData()).bytes)
        }
        assertTrue(file.length() > 0)
    }

    @Test
    fun theGitScreenAtBothWidthsAndGrounds() {
        val diff = FilesPlace.Changes(NODE, REPO.anchor, ROOT, "Unstaged:$QUESTION")
        for (ground in Ground.entries) {
            board("desk", DESKTOP, REPO, ground)
            board("phone", PORTRAIT, REPO, ground)
            board("phone-diff", PORTRAIT, diff, ground)
        }
        val branch = FilesPlace.Branch(NODE, REPO.anchor, ROOT, "main")
        for ((name, size) in listOf("desk" to DESKTOP, "phone" to PORTRAIT)) {
            board("branch-$name", size, branch, Ground.Dark)
            board("commit-$name", size, FilesPlace.Commit(NODE, REPO.anchor, ROOT, SHA), Ground.Light)
        }
        board("narrow-desk", 900.dp to 800.dp, REPO, Ground.Dark)
    }

    @Test
    fun aReviewInHand() = runComposeUiTest {
        val node = GitNode()
        setContent { WithDesk(RecordingDesk { GitAnswer(ok = false, code = "git_rejected", message = "! [rejected] review-ui -> review-ui (fetch first)") }) { Stage(node, Stack(FilesPlace.Changes(NODE, REPO.anchor, ROOT, "Unstaged:$QUESTION"))) } }
        fun press(label: String) {
            waitUntilAtLeastOneExists(hasContentDescription(label), 5_000)
            onNodeWithContentDescription(label).performClick()
            waitForIdle()
        }
        fun shot(name: String) {
            val image = onNode(isRoot()).captureToImage().asSkiaBitmap()
            File("build/artboards/git-$name.png").writeBytes(requireNotNull(Image.makeFromBitmap(image).encodeToData()).bytes)
        }
        press("Pick line 103 of $QUESTION")
        press("Pick line 104 of $QUESTION")
        shot("picked")
        press("Comment on the picked lines")
        onNodeWithContentDescription("Comment on $QUESTION:103-104").performTextInput("Say why forty, or let the test say it.")
        shot("writing")
        press("Add comment")
        shot("commented")
        press("Finish the review, 1 comment")
        shot("tray")
        press("Not yet")
        press("Discard change 1 of $QUESTION")
        shot("discard")
        press("Discard")
        shot("refused")
    }
}
