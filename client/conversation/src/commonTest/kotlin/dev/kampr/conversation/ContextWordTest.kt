package dev.kampr.conversation

import dev.kampr.shared.wire.ContextUse
import kotlin.test.Test
import kotlin.test.assertEquals

class ContextWordTest {
    @Test
    fun aKnownWindowIsSaidAndAnUnknownOneIsLeftOut() {
        assertEquals("1k of 200k tokens", contextWord(ContextUse(used = 1200, total = 200_000)))
        assertEquals("1k tokens", contextWord(ContextUse(used = 1200, total = 0)))
    }
}
