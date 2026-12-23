package dev.kampr.conversation.md

// Past this a chat app's code block breaks the lines itself, and with them the columns.
private const val WIDEST = 90
private const val WIDEST_CELL = 24

// A table as a code block already padded to its columns: chat apps draw no markdown table, and their
// prose face lines nothing up.
internal fun tableText(table: MdBlock.Table, plain: (String) -> String): String {
    val columns = table.header.size
    val head = table.header.map { plain(it).replace('\n', ' ') }
    val rows = table.rows.map { row -> List(columns) { plain(row.getOrElse(it) { "" }).replace('\n', ' ') } }
    val natural = List(columns) { column -> (rows + listOf(head)).maxOf { cells(it[column]) }.coerceAtLeast(1) }
    val room = WIDEST - (3 * columns + 1)
    val widths = shareRoom(natural.map(Int::toFloat), WIDEST_CELL.toFloat(), room.toFloat()).map { it.toInt() }

    fun drawn(row: List<String>): List<String> {
        val wrapped = row.mapIndexed { column, cell -> wrapped(cell, widths[column]) }
        return List(wrapped.maxOf { it.size }) { line ->
            wrapped.withIndex().joinToString(" | ", "| ", " |") { (column, lines) ->
                padded(lines.getOrElse(line) { "" }, widths[column], table.aligns.getOrElse(column) { Align.Start })
            }
        }
    }

    val rule = widths.joinToString("|", "|", "|") { "-".repeat(it + 2) }
    val body = rows.map(::drawn)
    // A row of several lines ends where nothing says, unless something is drawn there.
    val ruled = body.any { it.size > 1 }
    val lines = drawn(head) + rule + body.flatMapIndexed { index, row -> if (ruled && index > 0) listOf(rule) + row else row }
    return lines.joinToString("\n", "```\n", "\n```")
}

private fun padded(text: String, width: Int, align: Align): String {
    val spare = (width - cells(text)).coerceAtLeast(0)
    val before = when (align) {
        Align.Start -> 0
        Align.Center -> spare / 2
        Align.End -> spare
    }
    return " ".repeat(before) + text + " ".repeat(spare - before)
}

private fun wrapped(text: String, width: Int): List<String> {
    if (cells(text) <= width) return listOf(text)
    val lines = mutableListOf<String>()
    var line = ""
    for (word in text.split(' ').filter { it.isNotEmpty() }.flatMap { pieces(it, width) }) {
        val longer = if (line.isEmpty()) word else "$line $word"
        if (cells(longer) <= width) {
            line = longer
        } else {
            lines += line
            line = word
        }
    }
    return lines + line
}

private fun pieces(word: String, width: Int): List<String> {
    if (cells(word) <= width) return listOf(word)
    val out = mutableListOf<String>()
    var piece = ""
    for (point in points(word)) {
        if (piece.isNotEmpty() && cells(piece + point) > width) {
            out += piece
            piece = ""
        }
        piece += point
    }
    return out + piece
}

private fun points(text: String): List<String> = buildList {
    var at = 0
    while (at < text.length) {
        val size = if (text[at].isHighSurrogate() && at + 1 < text.length && text[at + 1].isLowSurrogate()) 2 else 1
        add(text.substring(at, at + size))
        at += size
    }
}

private fun cells(text: String): Int = points(text).sumOf(::cellsOf)

private fun cellsOf(point: String): Int {
    val code = if (point.length == 2) 0x10000 + ((point[0].code - 0xD800) shl 10) + (point[1].code - 0xDC00) else point[0].code
    return when {
        code in JOINING || code == ZERO_WIDTH_JOINER || code in VARIATIONS -> 0
        WIDE.any { code in it } -> 2
        else -> 1
    }
}

private val JOINING = 0x300..0x36F
private const val ZERO_WIDTH_JOINER = 0x200D
private val VARIATIONS = 0xFE00..0xFE0F

// East Asian wide and full-width forms, and the symbols drawn as emoji without being asked to be.
private val WIDE = listOf(
    0x1100..0x115F, 0x231A..0x231B, 0x23E9..0x23EC, 0x23F0..0x23F0, 0x23F3..0x23F3, 0x25FD..0x25FE, 0x2614..0x2615,
    0x2648..0x2653, 0x267F..0x267F, 0x2693..0x2693, 0x26A1..0x26A1, 0x26AA..0x26AB, 0x26BD..0x26BE, 0x26C4..0x26C5,
    0x26CE..0x26CE, 0x26D4..0x26D4, 0x26EA..0x26EA, 0x26F2..0x26F3, 0x26F5..0x26F5, 0x26FA..0x26FA, 0x26FD..0x26FD,
    0x2705..0x2705, 0x270A..0x270B, 0x2728..0x2728, 0x274C..0x274C, 0x274E..0x274E, 0x2753..0x2755, 0x2757..0x2757,
    0x2795..0x2797, 0x27B0..0x27B0, 0x27BF..0x27BF, 0x2B1B..0x2B1C, 0x2B50..0x2B50, 0x2B55..0x2B55, 0x2E80..0x303E,
    0x3041..0xA4CF, 0xAC00..0xD7A3, 0xF900..0xFAFF, 0xFE30..0xFE6F, 0xFF00..0xFF60, 0xFFE0..0xFFE6, 0x1F300..0x1F64F,
    0x1F680..0x1F6FF, 0x1F7E0..0x1F7EB, 0x1F900..0x1F9FF, 0x1FA70..0x1FAFF, 0x20000..0x3FFFD,
)
