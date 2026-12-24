package dev.kampr.shared.push

// Set by the desktop app before it composes, because what draws a notification is the desktop's.
object DesktopShade {
    @Volatile
    var shade: Shade? = null
}

private class DesktopPush(override val shade: Shade) : PushPlatform by NoPush(PushCapability.Live)

actual fun createPushPlatform(): PushPlatform = DesktopShade.shade?.let(::DesktopPush) ?: NoPush()
