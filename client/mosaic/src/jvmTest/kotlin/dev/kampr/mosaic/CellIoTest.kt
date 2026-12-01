package dev.kampr.mosaic

import dev.kampr.shared.net.AttachmentBytes
import dev.kampr.shared.ui.PaneIo
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertTrue

private object Session : PaneIo by ArtboardIo {
    override val confirmsByDefault = true
    override val searchesTranscript = true
    override val growsPanes = true
    override suspend fun attachment(paneId: String, id: String) = AttachmentBytes.Ok(byteArrayOf(1), null)
    override suspend fun streamUrl(paneId: String, id: String) = "http://node/$id"
}

class CellIoTest {
    // A picture in a cell's transcript, its search, the device's destructive-command setting: a cell
    // is the same session, and only who may type differs.
    @Test
    fun aCellIsTheSessionItStandsInFor() = runBlocking {
        val cell = CellIo(Session, writable = true)
        assertTrue(cell.confirmsByDefault)
        assertTrue(cell.searchesTranscript)
        assertTrue(cell.growsPanes)
        assertIs<AttachmentBytes.Ok>(cell.attachment("n/p", "a"))
        assertEquals("http://node/a", cell.streamUrl("n/p", "a"))
    }
}
