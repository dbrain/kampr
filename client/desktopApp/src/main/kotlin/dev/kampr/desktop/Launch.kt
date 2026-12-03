package dev.kampr.desktop

sealed interface Launch {
    data object Window : Launch

    data class DropDown(val shown: Boolean) : Launch

    // Asks a running drop-down to show or hide, and becomes one, shown, if none is running.
    data object Toggle : Launch

    companion object {
        fun parse(args: Array<String>): Launch = when {
            "--toggle" in args -> Toggle
            "--dropdown" in args -> DropDown(shown = false)
            else -> Window
        }
    }
}
