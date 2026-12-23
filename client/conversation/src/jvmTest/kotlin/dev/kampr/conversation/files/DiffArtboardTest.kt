package dev.kampr.conversation.files

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.kampr.conversation.DESKTOP
import dev.kampr.conversation.DiffCard
import dev.kampr.conversation.PORTRAIT
import dev.kampr.conversation.renderArtboard
import dev.kampr.shared.theme.Kampr
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.DiffLayout
import dev.kampr.shared.ui.LocalDiffLayout
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

private val PATCH = """
diff --git a/crates/kampr-core/src/question.rs b/crates/kampr-core/src/question.rs
index 1111111..2222222 100644
--- a/crates/kampr-core/src/question.rs
+++ b/crates/kampr-core/src/question.rs
@@ -98,9 +98,10 @@ impl Question {
     pub fn secret(&self) -> bool {
-        matches!(self.shape, Shape::Secret)
+        matches!(self.shape, Shape::Secret | Shape::Screen)
     }
 
     /// Whether the command has the whole screen.
-    pub fn owns_the_screen(&self) -> bool {
-        self.screen
+    pub fn owns_the_screen(&self, rows: usize) -> bool {
+        // Its tail is not a prompt.
+        self.screen && rows > 40
     }
@@ -240,3 +241,3 @@ fn confirm(prompt: &str) -> Option<Shape> {
     let open = trimmed.rfind(close)?;
-    let inside = "[y/n]";
+    let inside = &trimmed[open + 1..];
     None
""".trim()

class DiffArtboardTest {
    @Test
    fun aDiffInOneColumnAndInTwoAndInAConversation() {
        for ((name, size) in listOf("wide" to DESKTOP, "phone" to PORTRAIT)) {
            val file = File("build/artboards/diff-$name.png")
            renderArtboard(size.first, size.second, SoftTheme, if (name == "phone") TypeScale.Phone else TypeScale.Desk, file) {
                CompositionLocalProvider(LocalDiffLayout provides DiffLayout()) {
                    Column(Modifier.fillMaxSize().background(Kampr.tokens.color.bg)) {
                        ChangesView("question.rs", listOf(Patch(Side.Unstaged, PATCH)), Modifier.weight(1f))
                        DiffCard("/r/question.rs", PATCH, "", Modifier.padding(12.dp).fillMaxWidth())
                    }
                }
            }
            assertTrue(file.length() > 0)
        }
    }
}
