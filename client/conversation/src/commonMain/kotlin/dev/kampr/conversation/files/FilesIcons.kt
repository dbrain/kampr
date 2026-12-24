package dev.kampr.conversation.files

import dev.kampr.shared.ui.Glyph
import dev.kampr.shared.ui.Icon

object FilesIcons {
    val file = Icon(16f, 1.6f, listOf(Glyph.Trace("M4 1.8h5.2L12.4 5v9.2H4Z"), Glyph.Trace("M9 1.8V5.2h3.4")))
    val up = Icon(16f, 1.7f, listOf(Glyph.Trace("M8 13V3.4M4 7.2 8 3.2l4 4")))
    val eye = Icon(16f, 1.6f, listOf(Glyph.Trace("M1.4 8S3.8 3.4 8 3.4 14.6 8 14.6 8 12.2 12.6 8 12.6 1.4 8 1.4 8Z"), Glyph.Round(8f, 8f, 2f)))
    val stage = Icon(16f, 1.6f, listOf(Glyph.Frame(1.8f, 1.8f, 12.4f, 12.4f, 2f), Glyph.Trace("M8 5v6M5 8h6")))
    val unstage = Icon(16f, 1.6f, listOf(Glyph.Frame(1.8f, 1.8f, 12.4f, 12.4f, 2f), Glyph.Trace("M5 8h6")))
    val unread = Icon(16f, 1.6f, listOf(Glyph.Frame(1.8f, 1.8f, 12.4f, 12.4f, 2f)))
    val read = Icon(16f, 1.6f, listOf(Glyph.Frame(1.8f, 1.8f, 12.4f, 12.4f, 2f), Glyph.Trace("M4.8 8.2 7 10.4l4.2-4.8")))
    val more = Icon(16f, 1.6f, listOf(Glyph.Trace("M5 5.6 8 2.6l3 3M5 10.4l3 3 3-3")))
    val commit = Icon(16f, 1.6f, listOf(Glyph.Round(8f, 8f, 2.6f), Glyph.Trace("M1.4 8h4M10.6 8h4")))
}
