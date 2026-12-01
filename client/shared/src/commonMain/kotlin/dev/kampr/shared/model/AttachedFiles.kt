package dev.kampr.shared.model

// A file a reply holds, and the words in the box that stand for it: its own label, or the token the
// pane drew for a picture this client placed. None for one refused or on its way into the pane.
class AttachedFile(val file: PendingFile, val label: String?)

// The label or token each file would be written as, whether or not the box holds it now.
fun labelsOf(files: List<PendingFile>, mirror: ComposerMirror?): List<String> = files.mapNotNull { labelOf(it, mirror) }

// In the order the reply names them, and after those the ones it has no words for. A picture just
// placed has none until the pane's line comes back with its token.
fun attachedIn(text: String, files: List<PendingFile>, mirror: ComposerMirror?): List<AttachedFile> {
    val (named, rest) = files.map { it to labelOf(it, mirror) }.partition { (_, label) -> label != null && label in text }
    return named.sortedBy { (_, label) -> text.indexOf(label.orEmpty()) }.map { (file, label) -> AttachedFile(file, label) } +
        rest.filter { (file, label) -> file.state !is PendingFile.State.Placed || (label == null && mirror?.awaits(file.state.text) == true) }
            .map { (file, _) -> AttachedFile(file, null) }
}

private fun labelOf(file: PendingFile, mirror: ComposerMirror?): String? = when (val state = file.state) {
    is PendingFile.State.Placed -> mirror?.tokenOf(state.text)
    else -> file.label
}
