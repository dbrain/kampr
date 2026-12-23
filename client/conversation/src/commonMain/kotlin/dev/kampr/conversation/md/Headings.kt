package dev.kampr.conversation.md

import androidx.compose.foundation.ScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import kotlinx.coroutines.launch

internal class Headings(private val scroll: ScrollState) {
    private val placed = HashMap<String, LayoutCoordinates>()
    private var page: LayoutCoordinates? = null

    // Goes after the scroll in its chain, so that what is measured from it does not move with it.
    fun page(): Modifier = Modifier.onPlaced { page = it }

    // Of two headings that read the same, a link means the first.
    fun heading(text: String): Modifier = Modifier.onPlaced { at ->
        val slug = headingSlug(text)
        if (placed[slug]?.isAttached != true) placed[slug] = at
    }

    suspend fun show(slug: String) {
        val page = page?.takeIf { it.isAttached } ?: return
        val heading = placed[slug]?.takeIf { it.isAttached } ?: return
        scroll.animateScrollTo(page.localPositionOf(heading, Offset.Zero).y.toInt())
    }
}

internal val LocalHeadings = compositionLocalOf<Headings?> { null }

@Composable
internal fun HeadingLinks(headings: Headings, content: @Composable () -> Unit) {
    val beyond = LocalUriHandler.current
    val scope = rememberCoroutineScope()
    val handler = remember(headings, beyond, scope) {
        object : UriHandler {
            override fun openUri(uri: String) {
                val slug = headingOfLink(uri) ?: return beyond.openUri(uri)
                scope.launch { headings.show(slug) }
            }
        }
    }
    CompositionLocalProvider(LocalUriHandler provides handler, LocalHeadings provides headings, content = content)
}
