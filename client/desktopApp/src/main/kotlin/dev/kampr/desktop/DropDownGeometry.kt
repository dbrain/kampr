package dev.kampr.desktop

import java.awt.Insets
import java.awt.Rectangle

data class DropDownSize(val width: Int, val height: Int) {
    companion object {
        fun from(args: Array<String>, env: Map<String, String>) = DropDownSize(
            width = percent(flag(args, "--width")) ?: percent(env["KAMPR_DROPDOWN_WIDTH"]) ?: 100,
            height = percent(flag(args, "--height")) ?: percent(env["KAMPR_DROPDOWN_HEIGHT"]) ?: 50,
        )

        private fun flag(args: Array<String>, name: String) = args.firstNotNullOfOrNull { it.removePrefix("$name=").takeIf { value -> value != it } }

        private fun percent(value: String?) = value?.toIntOrNull()?.takeIf { it in 1..100 }
    }
}

fun dropDownBounds(screen: Rectangle, insets: Insets, size: DropDownSize): Rectangle {
    val usableWidth = screen.width - insets.left - insets.right
    val usableHeight = screen.height - insets.top - insets.bottom
    val width = usableWidth * size.width / 100
    val height = usableHeight * size.height / 100
    return Rectangle(screen.x + insets.left + (usableWidth - width) / 2, screen.y + insets.top, width, height)
}

enum class ToggleAction { Show, Raise, Hide }

fun toggleAction(visible: Boolean, focused: Boolean): ToggleAction = when {
    !visible -> ToggleAction.Show
    focused -> ToggleAction.Hide
    else -> ToggleAction.Raise
}
