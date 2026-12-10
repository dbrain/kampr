package dev.kampr.shared.platform

// A tab opened while a tap is still being handled, for a URL that only arrives after it: a browser
// refuses a tab a page asks for once the tap is over. Null where links open some other way.
interface ReservedTab {
    fun go(url: String)
    fun close()
}

expect fun reserveTab(): ReservedTab?
