package dev.kampr.shared.ui

import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs

private const val KEY_FULL = "reading.full"

// Whether a document is read across the whole window or in a column, remembered by this device.
@Stable
class ReadingWidth(private val prefs: Prefs = MemoryPrefs()) {
    var full: Boolean by mutableStateOf(prefs.get(KEY_FULL) == "1")
        private set

    fun fill(on: Boolean) {
        full = on
        prefs.set(KEY_FULL, if (on) "1" else null)
    }
}

val LocalReadingWidth: ProvidableCompositionLocal<ReadingWidth> = staticCompositionLocalOf { ReadingWidth() }
