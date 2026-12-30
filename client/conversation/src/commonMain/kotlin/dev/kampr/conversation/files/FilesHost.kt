package dev.kampr.conversation.files

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import dev.kampr.conversation.git.BranchView
import dev.kampr.conversation.git.CommitView
import dev.kampr.conversation.git.GitScreen
import dev.kampr.conversation.git.PullScreen
import dev.kampr.shared.ui.FilesNav
import dev.kampr.shared.ui.FilesPlace

@Composable
fun FilesHost(place: FilesPlace, nav: FilesNav, modifier: Modifier = Modifier) {
    when (place) {
        is FilesPlace.Dir -> DirView(place, nav, modifier)
        is FilesPlace.Repo -> GitScreen(place, place.path, null, nav, modifier)
        is FilesPlace.Changes -> GitScreen(place, place.repo, place.at, nav, modifier)
        is FilesPlace.Branch -> BranchView(place, nav, modifier)
        is FilesPlace.Pull -> PullScreen(place, nav, modifier)
        is FilesPlace.Commit -> CommitView(place, nav, modifier)
        is FilesPlace.File -> FileView(place, nav, modifier)
        is FilesPlace.Record -> RecordView(place, nav, modifier)
    }
}
