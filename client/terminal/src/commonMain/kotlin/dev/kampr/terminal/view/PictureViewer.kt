package dev.kampr.terminal.view

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.kampr.shared.model.PanePictures
import dev.kampr.shared.model.Picture
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.ui.GlyphAction
import dev.kampr.shared.ui.KamprIcons
import dev.kampr.shared.ui.ZoomImage
import dev.kampr.terminal.render.GridPoint
import dev.kampr.terminal.render.NO_IMAGE
import dev.kampr.terminal.render.Placeholders
import dev.kampr.terminal.render.ResolvedStyles
import dev.kampr.terminal.render.Slot
import dev.kampr.terminal.render.SurfaceRows

const val PICTURE_VIEWER = "picture-viewer"

private val CLOSE_TOUCH = 48.dp

// docs/32: the picture a program drew, opened over the pane in the viewer a file opens in.
@Composable
internal fun PictureViewer(picture: Picture, onClose: () -> Unit) {
    val tokens = Kampr.tokens
    Box(Modifier.fillMaxSize().background(tokens.color.bg).testTag(PICTURE_VIEWER)) {
        ZoomImage(picture.image, "Picture from the pane")
        GlyphAction(
            KamprIcons.cross,
            "Close the picture",
            tokens.color.dim,
            CLOSE_TOUCH,
            Modifier.align(Alignment.TopEnd).padding(8.dp),
            onClick = onClose,
        )
    }
}

// The picture a placeholder cell shows, once it has one: an empty box has nothing to open. The
// row is read whole, as the renderer reads it, because a cell with no column mark continues the
// one to its left.
internal fun pictureAt(rows: SurfaceRows, styles: ResolvedStyles, pictures: PanePictures, point: GridPoint): Picture? {
    val cols = rows.cols
    if (point.col !in 0 until cols) return null
    val glyphs = IntArray(cols)
    val styleIds = IntArray(cols)
    val marks = Array(cols) { "" }
    if (!rows.into(point.row, glyphs, styleIds, null, marks)) return null
    var left: Slot? = null
    for (col in 0..point.col) {
        val fg = styles.image[styles.clamp(styleIds[col])]
        left = if (glyphs[col] != Placeholders.BASE || fg == NO_IMAGE) null else Placeholders.read(Placeholders.BASE, marks[col], fg, left)
    }
    return left?.let { pictures.picture(it.image) }
}
