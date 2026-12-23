package dev.kampr.shared.ui

import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import dev.kampr.shared.platform.MemoryPrefs
import dev.kampr.shared.platform.Prefs

private const val KEY_SPLIT = "diff.split"

// Whether a diff is read in one column or two, remembered by this device. Until somebody picks,
// the room there is for it decides.
@Stable
class DiffLayout(private val prefs: Prefs = MemoryPrefs()) {
    private var chosen: Boolean? by mutableStateOf(prefs.get(KEY_SPLIT)?.let { it == "1" })

    fun split(roomy: Boolean): Boolean = chosen ?: roomy

    fun choose(split: Boolean) {
        chosen = split
        prefs.set(KEY_SPLIT, if (split) "1" else "0")
    }
}

val LocalDiffLayout: ProvidableCompositionLocal<DiffLayout> = staticCompositionLocalOf { DiffLayout() }
