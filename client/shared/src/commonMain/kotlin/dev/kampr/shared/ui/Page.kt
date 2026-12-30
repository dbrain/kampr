package dev.kampr.shared.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kampr.shared.theme.BorderSpec
import dev.kampr.shared.theme.Kampr

// True where a screen stands beside the sidebar, so its title line is a pane's rather than a phone's.
val LocalPageWide = compositionLocalOf { false }

internal val PAGE_EDGE = 16.dp
internal val PAGE_MAX = 760.dp

private val SEAM = 1.dp

@Composable
internal fun Rule(modifier: Modifier = Modifier) = Divider(modifier.fillMaxWidth().height(SEAM))

@Composable
internal fun Modifier.ruled(): Modifier = edgeBottom(BorderSpec(SEAM, Kampr.tokens.color.line))

// Every screen's one title line, the same as a pane's and as What happened's.
@Composable
internal fun PageBar(
    title: String,
    onBack: (() -> Unit)? = null,
    aside: String? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val tokens = Kampr.tokens
    val wide = LocalPageWide.current
    val target = if (wide) LANDSCAPE_TOUCH else TOUCH
    Row(
        Modifier.fillMaxWidth().padding(start = if (onBack == null) PAGE_EDGE else 4.dp, end = 4.dp).touchable(target),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(if (onBack == null) 9.dp else 4.dp),
    ) {
        if (onBack != null) BackAction("Back", onBack, target = target)
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            KText(title, if (wide) tokens.type.bodyStrong else tokens.type.paneTitle, tokens.color.text, Modifier.weight(1f, fill = false).asHeading())
            aside?.let { KText(it, tokens.type.captionSmall, tokens.color.mute) }
        }
        actions()
    }
    Rule()
}

@Composable
internal fun Page(
    title: String,
    onBack: (() -> Unit)?,
    modifier: Modifier = Modifier,
    aside: String? = null,
    actions: @Composable RowScope.() -> Unit = {},
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier.fillMaxSize().background(Kampr.tokens.color.bg)) {
        PageBar(title, onBack, aside, actions)
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.widthIn(max = PAGE_MAX).fillMaxWidth()) {
                content()
                Box(Modifier.height(LocalSafeArea.current.bottom + 12.dp))
            }
        }
    }
}

@Composable
internal fun PageRow(modifier: Modifier = Modifier, gap: Dp = 10.dp, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxWidth().ruled().then(modifier).padding(horizontal = PAGE_EDGE, vertical = 13.dp),
        verticalArrangement = Arrangement.spacedBy(gap),
        content = content,
    )
}

@Composable
internal fun PageSection(text: String) {
    val tokens = Kampr.tokens
    LabelText(
        text,
        tokens.type.captionSmall.copy(fontWeight = tokens.label.weight),
        tokens.color.mute,
        Modifier.fillMaxWidth().ruled().padding(start = PAGE_EDGE, top = 20.dp, end = PAGE_EDGE, bottom = 7.dp).asHeading(),
    )
}

@Composable
internal fun PageNote(text: String, modifier: Modifier = Modifier) {
    val tokens = Kampr.tokens
    KText(text, tokens.type.captionSmall, tokens.color.mute, modifier.padding(horizontal = PAGE_EDGE, vertical = 13.dp), maxLines = 4)
}

// A page behind a row: what it is, a line about it, and the chevron that says it opens.
@Composable
internal fun NavRow(icon: Icon, title: String, detail: String, label: String, onOpen: () -> Unit) {
    val tokens = Kampr.tokens
    PageRow(Modifier.touchable().action(label, onOpen)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(13.dp)) {
            IconGlyph(icon, 17.dp, tokens.color.dim)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                KText(title, tokens.type.bodyStrong, tokens.color.text, maxLines = 2)
                KText(detail, tokens.type.captionSmall, tokens.color.dim, maxLines = 5)
            }
            IconGlyph(KamprIcons.chevronRight, 13.dp, tokens.color.mute)
        }
    }
}
