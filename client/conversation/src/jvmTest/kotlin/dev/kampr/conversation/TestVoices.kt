package dev.kampr.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics

// A decoder this test drives, in place of the device's own. The desktop's is deliberately not used
// here: opening a JDK audio line starts AWT inside the test JVM and deadlocks the Compose harness,
// which is the whole reason [LocalVoices] exists — see the comment on `Audio.jvm.kt`.
internal class Decoder(
    private val types: Set<String> = setOf("audio/wav"),
    private val deaf: Boolean = false,
    private val lasts: Long? = null,
) : Voices {
    var latest: Sounding? = null

    override fun canPlay(mime: String?): Boolean = audioType(mime) in types

    override fun stream(url: String, mime: String?, headers: Map<String, String>): Voice = Sounding(url, headers, deaf, lasts).also { latest = it }
}

internal class Sounding(val url: String, val headers: Map<String, String>, failed: Boolean, override val durationMs: Long?) : Voice {
    override var playing = false
        private set
    var looks = 0
        private set
    private var at = 0L
    override val positionMs: Long
        get() = at.also { looks++ }
    override var failed = failed
        private set

    fun ended() {
        playing = false
    }

    fun dropped() {
        failed = true
        playing = false
    }

    override fun play() {
        if (!failed) playing = true
    }

    override fun pause() {
        playing = false
    }

    override fun seek(ms: Long) {
        at = ms
    }

    override fun release() {
        playing = false
    }
}

// A video player this test can see, in place of a `<video>` element or an Android `VideoView`.
internal class Projector(private val types: Set<String> = setOf("video/mp4")) : Films {
    var shown: String? = null
    var sent: Map<String, String>? = null
    private var failing: (() -> Unit)? = null

    fun dropped() = requireNotNull(failing) { "no screen is showing" }()

    override fun canPlay(mime: String?): Boolean = videoType(mime) in types

    @Composable
    override fun Screen(url: String, headers: Map<String, String>, name: String, onFailed: () -> Unit, modifier: Modifier) {
        shown = url
        sent = headers
        failing = onFailed
        Box(modifier.fillMaxSize().semantics { contentDescription = "Playing $name" })
    }
}
