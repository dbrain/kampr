package dev.kampr.shared.platform

import kotlinx.browser.window
import org.w3c.dom.Window

// Not `noopener` in the features: with it `window.open` returns null, and there is no tab to
// point anywhere. The opener is cut by hand instead, before the dev server's page loads in it.
private fun cutOpener(tab: Window) {
    js("tab.opener = null")
}

private class BrowserTab(private val tab: Window) : ReservedTab {
    override fun go(url: String) {
        tab.location.href = url
    }

    override fun close() = tab.close()
}

actual fun reserveTab(): ReservedTab? {
    val tab = runCatching { window.open("about:blank", "_blank") }.getOrNull() ?: return null
    cutOpener(tab)
    return BrowserTab(tab)
}
