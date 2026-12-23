package dev.kampr.conversation.diff

import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.runtime.Stable
import androidx.compose.ui.unit.dp

// Room for two columns of code, and for a list of files beside them.
internal val ROOMY = 840.dp

@Stable
internal class ReadPatch(text: String) {
    val rows: List<PatchRow> = parsePatch(text)
    val counts: DiffCounts = countsOf(rows)
    val digits: Int = digitsOf(rows)
    val split: List<SplitRow> by lazy { splitRows(rows) }

    fun size(split: Boolean) = if (split) this.split.size else rows.size
}

internal fun LazyListScope.patchRows(patch: ReadPatch, look: DiffLook, split: Boolean, key: String = "row") {
    items(patch.size(split), key = { "$key-$it" }, contentType = { "row" }) { at ->
        if (split) SideRow(patch.split[at], look) else UnifiedRow(patch.rows[at], look)
    }
}
