package dev.kampr.terminal.render

import dev.kampr.shared.model.Tokens
import dev.kampr.shared.model.tokensAt

// The things one press could mean, narrowest first, and the one it is taken for now.
class Steps<out T>(val all: List<T>, val at: Int) {
    val here: T get() = all[at]
    val narrower: Steps<T>? get() = if (at > 0) Steps(all, at - 1) else null
    val wider: Steps<T>? get() = if (at < all.lastIndex) Steps(all, at + 1) else null
}

// What a tap offers: something that opens, or with `copies` anything worth copying, and the steps
// either side of it. A file is only a path to a device that may not type (docs/22).
fun offersAt(line: String, offset: Int, cwd: String?, opens: Boolean, copies: Boolean): Steps<Target>? {
    val tokens = tokensAt(line, offset)
    val found = detectTarget(line, offset, cwd)?.let { if (it.kind == TargetKind.File && !opens) it.copy(kind = TargetKind.Path) else it }
    val texts = tokens?.steps.orEmpty().map { Target(it.text, TargetKind.Text, it.range) }
    if (found == null) return tokens?.takeIf { copies && it.offers }?.let { Steps(texts, it.best) }
    val narrower = texts.filter { it.range != found.range && it.range.first >= found.range.first && it.range.last <= found.range.last }
    val wider = texts.filter { it.range != found.range && it.range.first <= found.range.first && it.range.last >= found.range.last }
    return Steps(narrower + found + wider, narrower.size)
}

// What a press held still, or a double click, selects. A gap between words is its own cell.
fun selectionsAt(text: LogicalText, cell: GridPoint, block: Boolean): Steps<Selection> {
    val (line, offset) = text.lineAt(cell.row, cell.col)
    val tokens: Tokens? = tokensAt(line, offset)
    val spans = tokens?.steps?.map { text.spanOf(cell.row, it.range)?.copy(block = block) }
    if (spans == null || null in spans) return Steps(listOf(Selection(cell, cell, block)), 0)
    return Steps(spans.filterNotNull(), tokens.best)
}
