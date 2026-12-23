package dev.kampr.conversation.files

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import dev.kampr.conversation.DESKTOP
import dev.kampr.conversation.PORTRAIT
import dev.kampr.conversation.renderArtboard
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalReadingWidth
import dev.kampr.shared.ui.ReadingWidth
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

private val PAGE = """
# Kampr

See [the setup guide](setup.md), [what a table does](#tables) and [the site](https://kampr.dev). ${"Remote access to your herd: a node beside each machine and a client that reaches it from a phone or a browser. ".repeat(3)}

## Tables

| crate | what it **does** | tests |
|:--|---|--:|
| `kampr-core` | Providers, the pane registry, stream supervision and the wire encoder | 203 |
| `kampr-tui` | The terminal client ✅ | 451 |

- a list item that links to [another file](../README.md)
""".trim()

class MarkdownReaderArtboardTest {
    @Test
    fun aPageInAColumnAcrossTheWindowAndOnAPhone() {
        for ((name, size, full) in listOf(Triple("column", DESKTOP, false), Triple("full", DESKTOP, true), Triple("phone", PORTRAIT, false))) {
            val file = File("build/artboards/reader-$name.png")
            renderArtboard(size.first, size.second, SoftTheme, if (name == "phone") TypeScale.Phone else TypeScale.Desk, file) {
                CompositionLocalProvider(LocalReadingWidth provides ReadingWidth().apply { fill(full) }) {
                    TextFile("01JNODE/w3:p2", "index.md", "/home/u/docs/index.md", TextStream.whole(PAGE.encodeToByteArray(), "text/markdown"), Modifier.fillMaxSize().background(Kampr.tokens.color.bg))
                }
            }
            assertTrue(file.length() > 0)
        }
    }
}
