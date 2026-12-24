package dev.kampr.conversation.git

import dev.kampr.conversation.diff.PatchRow
import dev.kampr.conversation.diff.SplitRow
import dev.kampr.conversation.diff.splitRows
import dev.kampr.shared.review.ReviewComment

sealed interface Piece {
    data class Hunk(val at: Int, val row: PatchRow.Hunk) : Piece
    data class One(val row: PatchRow) : Piece
    data class Two(val row: SplitRow) : Piece
    data class Said(val comment: ReviewComment, val standing: Standing) : Piece
    data class Writing(val comment: ReviewComment) : Piece
    data class Note(val text: String) : Piece
    data object Below : Piece
}

// One file's rows with what is said about them set under the last line each comment is about. One
// whose lines are not here, or not as they were, comes before the first row.
fun piecesOf(rows: List<PatchRow>, split: Boolean, comments: List<ReviewComment>, writing: ReviewComment?, below: Boolean, note: String? = null): List<Piece> {
    val under = mutableMapOf<LineRef, MutableList<Piece>>()
    val above = mutableListOf<Piece>()
    for (comment in comments.filter { it.id != writing?.id } + listOfNotNull(writing)) {
        val standing = standing(comment, rows)
        val piece = if (comment === writing) Piece.Writing(comment) else Piece.Said(comment, standing)
        if (standing == Standing.InPlace) under.getOrPut(LineRef(comment.side, comment.last)) { mutableListOf() } += piece else above += piece
    }
    var hunk = 0
    return buildList {
        note?.let { add(Piece.Note(it)) }
        addAll(above)
        fun line(line: PatchRow.Line?) = line?.ref?.let(under::remove)?.let(::addAll)
        fun whole(row: PatchRow) = add(if (row is PatchRow.Hunk) Piece.Hunk(hunk++, row) else Piece.One(row))
        if (split) {
            for (row in splitRows(rows)) {
                when (row) {
                    is SplitRow.Whole -> whole(row.row)

                    is SplitRow.Pair -> {
                        add(Piece.Two(row))
                        line(row.left)
                        line(row.right)
                    }
                }
            }
        } else {
            for (row in rows) {
                whole(row)
                line(row as? PatchRow.Line)
            }
        }
        if (below) add(Piece.Below)
    }
}

// The changed lines of hunk `at`.
fun hunkLines(rows: List<PatchRow>, at: Int): List<PatchRow.Line> {
    var hunk = -1
    return rows.mapNotNull { row ->
        if (row is PatchRow.Hunk) hunk++
        (row as? PatchRow.Line)?.takeIf { hunk == at && it.changed }
    }
}
