package dev.kampr.shared

import dev.kampr.shared.model.PendingFiles
import kotlin.test.Test
import kotlin.test.assertEquals

class PendingFilesTest {
    @Test
    fun aFileAskedAfterBeforeItWentIsWaitedOnFromItsLastChunk() {
        val files = PendingFiles()
        val id = files.add("shot.png", byteArrayOf(1), inline = true).id
        files.waiting(id, 0.0)
        files.uploading(id, going = true)
        files.uploading(id, going = false)
        assertEquals(40_000.0, files.waiting(id, 40_000.0))
    }
}
