package dev.kampr.terminal.view

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.net.graphicAttachmentId
import dev.kampr.shared.ui.PaneIo

@Composable
internal fun ServePictures(pane: PaneState, io: PaneIo) {
    LaunchedEffect(pane, io) { pane.pictures.serve { io.attachment(pane.id, graphicAttachmentId(it)) } }
}
