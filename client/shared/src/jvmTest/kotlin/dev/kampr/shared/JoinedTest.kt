package dev.kampr.shared

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.v2.runComposeUiTest
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.SoftTheme
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.ui.LocalSheetWide
import dev.kampr.shared.ui.SheetActions
import kotlin.test.Test
import kotlin.test.assertEquals

@OptIn(ExperimentalTestApi::class)
class JoinedTest {
    @Test
    fun aSheetsButtonsShareOneEdgeOnAPhoneAndInADialog() {
        for (wide in listOf(false, true)) {
            runComposeUiTest {
                setContent {
                    CompositionLocalProvider(LocalTokens provides tokensFor(SoftTheme, TypeScale.Phone, Ground.Dark), LocalSheetWide provides wide) {
                        Column(Modifier.size(411.dp, 200.dp)) { SheetActions("Remove container", {}, onCancel = {}, danger = true) }
                    }
                }
                val cancel = onNodeWithContentDescription("Cancel").getUnclippedBoundsInRoot()
                val remove = onNodeWithContentDescription("Remove container").getUnclippedBoundsInRoot()
                assertEquals(1f, (remove.left - cancel.right).value, 0.6f, "wide: $wide")
                assertEquals(cancel.top to cancel.bottom, remove.top to remove.bottom, "wide: $wide")
                assertEquals(391f, remove.right.value, 1f, "wide: $wide")
            }
        }
    }
}
