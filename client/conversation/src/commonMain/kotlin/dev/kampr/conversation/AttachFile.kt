package dev.kampr.conversation

import dev.kampr.conversation.files.HeldBytes
import dev.kampr.shared.model.PaneState
import dev.kampr.shared.model.PendingFile
import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.platform.PickedFile
import dev.kampr.shared.ui.FilesPlace
import dev.kampr.shared.ui.PaneIo
import dev.kampr.shared.ui.recordPlace
import dev.kampr.shared.wire.Attachment
import dev.kampr.shared.wire.ClientMsg
import kotlin.io.encoding.Base64

// The ceiling the node applies, applied here as well. Sending eight megabytes up a phone link to be
// refused at the other end is a minute of somebody's tethering spent on a certain no.
internal const val MOST_BYTES_HANDED_OVER = 8 * 1024 * 1024

// A box that is the pane's line takes the file in the pane, at the reply box's caret: the node
// types it there, a harness that draws a picture draws its token (#620), and it comes back as the
// line this box mirrors. Any other box holds it as a label at its caret, and the node writes the
// bytes and types nothing (`typed = false`): a path typed now would sit on the harness's input line
// and come straight back as the desk line over this box. `live` is a box that may type.
internal fun attach(pane: PaneState, io: PaneIo, picked: PickedFile, live: Boolean = false) {
    val name = picked.name?.takeIf { it.isNotBlank() } ?: "the file"
    if (picked.bytes.isEmpty()) {
        pane.files.add(name, picked.bytes, PendingFile.State.Refused("that file is empty"))
        return
    }
    if (picked.bytes.size > MOST_BYTES_HANDED_OVER) {
        pane.files.add(name, ByteArray(0), PendingFile.State.Refused("larger than the 8 MiB a node will take"))
        return
    }
    pane.clearRefusal()
    val undelivered = pane.undelivered
    val placing = pane.mirror.place(pane.draft, pane.draftCaret, live)
    val picture = picked.mime?.startsWith("image/") == true
    val file = pane.files.add(name, picked.bytes, inline = placing != null, picture = picture)
    placing?.forEach { io.send(ClientMsg.InputText(pane.id, it)) }
    io.send(ClientMsg.Paste(pane.id, Base64.encode(picked.bytes), picked.name, typed = placing != null, id = file.id))
    // Dropped rather than queued, as a keystroke is, so a tile still saying "sending" would be a lie.
    if (pane.undelivered > undelivered) pane.files.refuse(file.id, "not sent, there is no connection to the node")
}

// The file viewer reads a record from the bytes this device holds before it asks the node, so a
// tile opens what was picked without a round trip and without an id the node would recognise.
internal fun openHeld(file: PendingFile, paneId: String, held: HeldBytes?, open: (FilesPlace) -> Unit) {
    val att = Attachment(id = "held:${file.id}", bytes = file.bytes.size.toLong(), name = file.name)
    held?.put(paneId, att.id, AttachmentBytes.Ok(file.bytes, null))
    open(recordPlace(paneId, att))
}
