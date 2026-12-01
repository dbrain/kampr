package dev.kampr.shared.theme

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.platform.Font
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import org.jetbrains.compose.resources.getFontResourceBytes
import org.jetbrains.compose.resources.rememberResourceEnvironment

@Composable
actual fun rememberFamily(faces: List<FontFace>, standIn: FontFamily?): FontFamily? {
    val environment = rememberResourceEnvironment()
    val held = rememberHeld(faces, environment, standIn.takeIf { faces.isEmpty() }, standIn = standIn) {
        if (faces.isEmpty()) return@rememberHeld standIn
        FontFamily(
            faces.map { face ->
                Font(face.id, getFontResourceBytes(environment, face.resource), face.weight, face.style)
            },
        )
    }
    return if (faces.isEmpty()) standIn else held
}

// A change of face keeps the one being drawn until the next is in hand, however long a node that is
// away makes that. With nothing to draw yet a failure is the caller's, as a missing font always was.
@Composable
internal fun <T : Any> rememberHeld(vararg keys: Any?, standIn: T? = null, load: suspend () -> T?): T? {
    val held by produceState(standIn, *keys) {
        while (true) {
            try {
                value = load()
                break
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (away: Exception) {
                if (value == null) throw away
                delay(RETRY_MS)
            }
        }
    }
    return held
}

private const val RETRY_MS = 3_000L
