package dev.kampr.shared

import dev.kampr.shared.platform.reserveTab
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

// window.open is replaced, so the test opens no window and can read what the page asked of it.
private fun stubOpen(blocked: Boolean) {
    js(
        """
        (function () {
            if (!globalThis.__kamprRealOpen) globalThis.__kamprRealOpen = window.open;
            globalThis.__kamprOpened = [];
            window.open = function (url, target) {
                var tab = { opener: window, closed: false, location: { href: url }, close: function () { this.closed = true; } };
                globalThis.__kamprOpened.push({ url: url, target: target, tab: tab });
                return blocked ? null : tab;
            };
        })()
        """,
    )
}

private fun restoreOpen() {
    js("(function () { if (globalThis.__kamprRealOpen) window.open = globalThis.__kamprRealOpen; })()")
}

private fun openedCount(): Int = js("globalThis.__kamprOpened.length")

private fun openedUrl(): String = js("globalThis.__kamprOpened[0].url")

private fun openedTarget(): String = js("globalThis.__kamprOpened[0].target")

private fun tabHref(): String = js("globalThis.__kamprOpened[0].tab.location.href")

private fun tabClosed(): Boolean = js("globalThis.__kamprOpened[0].tab.closed")

private fun tabHasOpener(): Boolean = js("globalThis.__kamprOpened[0].tab.opener != null")

class BrowserReservedTabTest {
    @AfterTest
    fun putOpenBack() = restoreOpen()

    @Test
    fun theTabIsABlankOneThatIsPointedAtTheForwardOnceItsUrlArrives() {
        stubOpen(blocked = false)
        val tab = assertNotNull(reserveTab())
        assertEquals(1, openedCount())
        assertEquals("about:blank", openedUrl())
        assertEquals("_blank", openedTarget())
        assertEquals(false, tabHasOpener(), "the dev server's page could reach back into Kampr's")
        tab.go("https://5173-haymaker.kampr.oldug.com/_kampr/open?t=tkt")
        assertEquals("https://5173-haymaker.kampr.oldug.com/_kampr/open?t=tkt", tabHref())
        assertEquals(false, tabClosed())
    }

    @Test
    fun aTabNobodyNeedsIsClosed() {
        stubOpen(blocked = false)
        assertNotNull(reserveTab()).close()
        assertEquals(true, tabClosed())
    }

    @Test
    fun aBlockedPopUpIsNoTab() {
        stubOpen(blocked = true)
        assertNull(reserveTab())
    }
}
