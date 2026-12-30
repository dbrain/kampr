package dev.kampr.shared.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import dev.kampr.shared.model.Lookup
import dev.kampr.shared.model.PullOf
import dev.kampr.shared.review.ReviewSide
import dev.kampr.shared.wire.Attachment

// Some lines of one file in a diff, by the numbers of one side of it.
@Immutable
data class DiffSpot(val path: String, val side: ReviewSide, val first: Int, val last: Int)

sealed interface FilesPlace {
    val nodeId: String
    val anchor: String

    data class Dir(override val nodeId: String, override val anchor: String, val path: String) : FilesPlace

    @Immutable
    data class File(override val nodeId: String, override val anchor: String, val path: String, val lookup: Lookup? = null, val line: Int? = null) : FilesPlace
    data class Repo(override val nodeId: String, override val anchor: String, val path: String) : FilesPlace

    // The diffs of a repository's changes, opened at the one `at` names.
    data class Changes(override val nodeId: String, override val anchor: String, val repo: String, val at: String) : FilesPlace

    // Every commit on the branch since `base`, as one diff.
    data class Branch(override val nodeId: String, override val anchor: String, val repo: String, val base: String, val at: DiffSpot? = null) : FilesPlace

    // The branch's pull request (docs/37 §8). `base` is what its commits are counted from, where the
    // summary says.
    data class Pull(override val nodeId: String, override val anchor: String, val repo: String, val of: PullOf, val base: String?) : FilesPlace
    data class Commit(override val nodeId: String, override val anchor: String, val repo: String, val sha: String) : FilesPlace
    data class Record(override val nodeId: String, override val anchor: String, val att: Attachment) : FilesPlace
}

interface FilesNav {
    fun open(place: FilesPlace)
    fun replace(place: FilesPlace)
    fun back()
    fun close()
}

val LocalOpenPlace: ProvidableCompositionLocal<(FilesPlace) -> Unit> = staticCompositionLocalOf { {} }

fun nodeOfPane(paneId: String): String = paneId.substringBefore('/')

fun filePlace(paneId: String, path: String, lookup: Lookup? = null): FilesPlace.File = FilesPlace.File(nodeOfPane(paneId), paneId, path, lookup)

fun recordPlace(paneId: String, att: Attachment): FilesPlace.Record = FilesPlace.Record(nodeOfPane(paneId), paneId, att)

internal class AppFilesNav(private val state: AppState) : FilesNav {
    override fun open(place: FilesPlace) = state.open(place)
    override fun replace(place: FilesPlace) = state.replaceFile(place)
    override fun back() = state.backFiles()
    override fun close() = state.closeFiles()
}

@Composable
internal fun FilesLayer(state: AppState, surfaces: PaneSurfaces, nav: FilesNav) {
    FilesStack(state.files) { surfaces.Files(it, nav, Modifier.modal(nav::back)) }
}

// Keyed by depth as well as place: the same folder twice on one stack is two visits, each with
// its own filter and scroll.
@Composable
fun FilesStack(places: List<FilesPlace>, content: @Composable (FilesPlace) -> Unit) {
    val keys = places.mapIndexed { depth, place -> "$depth $place" }
    val kept = rememberKept(keys)
    val top = places.lastOrNull() ?: return
    kept.Keep(keys.last()) { content(top) }
}
