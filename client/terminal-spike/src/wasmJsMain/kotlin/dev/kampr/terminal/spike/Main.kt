package dev.kampr.terminal.spike

import androidx.compose.ui.window.ComposeViewport
import kotlinx.browser.document

fun main() {
    ComposeViewport(document.body!!) {
        TerminalSpikeApp()
    }
}
