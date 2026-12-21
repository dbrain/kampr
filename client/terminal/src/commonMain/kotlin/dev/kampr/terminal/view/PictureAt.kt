package dev.kampr.terminal.view

import dev.kampr.shared.model.PanePictures
import dev.kampr.shared.net.originalPictureAttachmentId
import dev.kampr.shared.wire.Attachment
import dev.kampr.terminal.render.GridPoint
import dev.kampr.terminal.render.NO_IMAGE
import dev.kampr.terminal.render.Placeholders
import dev.kampr.terminal.render.ResolvedStyles
import dev.kampr.terminal.render.Slot
import dev.kampr.terminal.render.SurfaceRows

// The picture a placeholder cell shows (docs/32), as an attachment the files route opens (what it
// was drawn from, when the node keeps that), once the pane has it: an empty box has nothing to open. The row is read whole, as the renderer reads
// it, because a cell with no column mark continues the one to its left.
internal fun pictureAt(rows: SurfaceRows, styles: ResolvedStyles, pictures: PanePictures, point: GridPoint): Attachment? {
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
    val image = left?.image ?: return null
    pictures.picture(image) ?: return null
    return Attachment(originalPictureAttachmentId(image), kind = "image", name = "picture-$image")
}
