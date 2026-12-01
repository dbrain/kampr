package dev.kampr.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.model.PendingFiles
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.TOUCH
import java.awt.Color
import java.awt.GradientPaint
import java.awt.image.BufferedImage
import java.io.ByteArrayOutputStream
import java.io.File
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertTrue

private val OUT = File("build/artboards")

private fun picture(width: Int, height: Int, from: Color, to: Color): ByteArray {
    val image = BufferedImage(width, height, BufferedImage.TYPE_INT_RGB)
    val g = image.createGraphics()
    g.paint = GradientPaint(0f, 0f, from, width.toFloat(), height.toFloat(), to)
    g.fillRect(0, 0, width, height)
    g.dispose()
    return ByteArrayOutputStream().also { ImageIO.write(image, "png", it) }.toByteArray()
}

private fun held(): PendingFiles = PendingFiles().apply {
    fun ready(name: String, bytes: ByteArray, picture: Boolean) = add(name, bytes, PendingFile.State.Ready("/p/$name", "/p/$name "), picture = picture)
    ready("login-screen.png", picture(1080, 2400, Color(0x2B6CB0), Color(0xF6AD55)), true)
    ready("diagram.png", picture(1600, 900, Color(0x276749), Color(0xFAF089)), true)
    ready("release-notes-draft.pdf", ByteArray(4), false)
    add("uploading.png", picture(800, 800, Color(0x702459), Color(0xFBB6CE)), picture = true)
    add("huge.zip", ByteArray(4), PendingFile.State.Refused("larger than the 8 MiB a node will take"))
    ready("last.png", picture(600, 600, Color.DARK_GRAY, Color.LIGHT_GRAY), true)
}

class ComposerGalleryArtboardTest {
    private fun board(name: String, width: Dp, height: Dp, scale: TypeScale, ground: Ground, files: PendingFiles, touch: Dp = TOUCH) {
        val draft = "does " + files.all.mapNotNull { it.label }.joinToString(" ") + " match the mock?"
        withScene(width, height, SoftTheme, scale, ground, {
            Box(Modifier.fillMaxSize().background(Kampr.tokens.color.bg), contentAlignment = Alignment.BottomStart) {
                CompositionLocalProvider(LocalTouch provides touch) {
                    Composer("claude", enabled = true, onSend = {}, onAttach = {}, files = files.all, draft = draft)
                }
            }
        }) { scene ->
            var image = scene.render()
            repeat(30) {
                Thread.sleep(40)
                image = scene.render(it * 40_000_000L)
            }
            val out = File(OUT, "$name.png")
            out.parentFile.mkdirs()
            out.writeBytes(requireNotNull(image.encodeToData()).bytes)
            assertTrue(out.length() > 0)
        }
    }

    @Test
    fun aReplyHoldingFilesRendersOnAPhoneAndADeskInBothGrounds() {
        for (ground in listOf(Ground.Dark, Ground.Light)) {
            val on = ground.name.lowercase()
            board("composer-gallery-phone-$on", 360.dp, 280.dp, TypeScale.Phone, ground, held())
            board("composer-gallery-desk-$on", 900.dp, 280.dp, TypeScale.Desk, ground, held())
        }
        board("composer-gallery-landscape", 800.dp, 200.dp, TypeScale.Phone, Ground.Dark, held(), 40.dp)
        val one = PendingFiles().apply { add("shot.png", picture(900, 600, Color(0x2B6CB0), Color(0xF6AD55)), PendingFile.State.Ready("/p", "/p "), picture = true) }
        board("composer-gallery-one", 360.dp, 220.dp, TypeScale.Phone, Ground.Dark, one)
    }
}
