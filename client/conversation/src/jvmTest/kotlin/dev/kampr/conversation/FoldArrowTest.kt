package dev.kampr.conversation

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

// One arrow language in the pane: down to open what is folded, up to fold what is open. A fold
// drawn with a right arrow read as already open beside the message folds, which use up and down.
class FoldArrowTest {
    @Test
    fun everyFoldInThePaneOpensDownAndFoldsUp() {
        assertEquals(ConversationIcons.chevronUp, foldIcon(open = true))
        assertEquals(ConversationIcons.chevronDown, foldIcon(open = false))
        val sideways = File("src/commonMain/kotlin").walk()
            .filter { it.extension == "kt" }
            .flatMap { file -> file.readLines().mapIndexedNotNull { at, line -> "${file.name}:${at + 1}".takeIf { "chevronRight" in line && "chevronDown" in line } } }
            .toList()
        assertEquals(emptyList(), sideways, "a fold that still opens with a right arrow")
    }
}
