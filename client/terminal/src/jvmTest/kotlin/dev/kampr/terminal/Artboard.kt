package dev.kampr.terminal

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.platform.Font
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import dev.kampr.shared.theme.FamilyId
import dev.kampr.shared.theme.Ground
import dev.kampr.shared.theme.KamprFonts
import dev.kampr.shared.theme.KamprTokens
import dev.kampr.shared.theme.LocalTokens
import dev.kampr.shared.theme.ThemeSpec
import dev.kampr.shared.theme.TypeScale
import dev.kampr.shared.theme.on
import dev.kampr.shared.theme.typography
import java.io.File

val OUT: File = File("build/artboards")

internal fun terminalFamily(set: String): FontFamily {
    fun face(style: String, weight: FontWeight, slant: FontStyle = FontStyle.Normal) = Font(
        "$set-$style",
        File("../shared/src/commonMain/composeResources/font/terminal${set}_$style.ttf").readBytes(),
        weight,
        slant,
    )
    return FontFamily(
        face("regular", FontWeight.W400),
        face("bold", FontWeight.W700),
        face("italic", FontWeight.W400, FontStyle.Italic),
        face("bolditalic", FontWeight.W700, FontStyle.Italic),
    )
}

// Compose resources resolve fonts asynchronously and a headless render never waits for that, so
// the artboards load the same .ttf files straight off disk.
private fun family(id: FamilyId): FontFamily {
    val dir = File("../shared/src/commonMain/composeResources/font")
    fun face(name: String, weight: FontWeight) = Font(name, File(dir, "$name.ttf").readBytes(), weight)
    return when (id) {
        FamilyId.Manrope -> FontFamily(
            face("manrope_400", FontWeight.W400),
            face("manrope_500", FontWeight.W500),
            face("manrope_600", FontWeight.W600),
            face("manrope_700", FontWeight.W700),
            face("manrope_800", FontWeight.W800),
        )

        FamilyId.IbmPlexMono -> FontFamily(
            face("ibmplexmono_400", FontWeight.W400),
            face("ibmplexmono_500", FontWeight.W500),
            face("ibmplexmono_600", FontWeight.W600),
        )

        FamilyId.JetBrainsMono -> FontFamily(
            face("jetbrainsmono_400", FontWeight.W400),
            face("jetbrainsmono_500", FontWeight.W500),
            face("jetbrainsmono_700", FontWeight.W700),
        )

        FamilyId.InstrumentSans -> FontFamily(
            face("instrumentsans_400", FontWeight.W400),
            face("instrumentsans_500", FontWeight.W500),
            face("instrumentsans_600", FontWeight.W600),
        )

        FamilyId.Archivo -> FontFamily(
            face("archivo_500", FontWeight.W500),
            face("archivo_700", FontWeight.W700),
            face("archivo_900", FontWeight.W900),
        )
    }
}

fun tokensFor(spec: ThemeSpec, scale: TypeScale, ground: Ground = Ground.Dark): KamprTokens {
    val grounded = spec.on(ground)
    val fonts = KamprFonts(family(grounded.ui), family(grounded.mono), family(FamilyId.JetBrainsMono))
    return KamprTokens(grounded, fonts, typography(fonts, grounded.label, scale))
}

fun renderArtboard(
    width: Dp,
    height: Dp,
    spec: ThemeSpec,
    scale: TypeScale,
    file: File,
    ground: Ground = Ground.Dark,
    density: Density = Density(2f),
    content: @Composable () -> Unit,
) = onSceneThread {
    val scene = ImageComposeScene(
        width = with(density) { width.roundToPx() },
        height = with(density) { height.roundToPx() },
        density = density,
    ) {
        CompositionLocalProvider(LocalTokens provides tokensFor(spec, scale, ground)) {
            Box(Modifier.fillMaxSize()) { content() }
        }
    }
    try {
        // Twice: the first pass measures, the second paints what the measurement settled on.
        scene.render()
        val image = scene.render()
        file.parentFile.mkdirs()
        file.writeBytes(requireNotNull(image.encodeToData()).bytes)
    } finally {
        scene.close()
    }
}

// Every scene is driven on the AWT event thread: Compose posts its layout bookkeeping there, and a
// scene driven from the test's own thread can close over a half-updated list and throw (CMP-10678).
internal fun <T> onSceneThread(block: () -> T): T {
    if (javax.swing.SwingUtilities.isEventDispatchThread()) return block()
    var result: Result<T>? = null
    javax.swing.SwingUtilities.invokeAndWait { result = runCatching(block) }
    return result!!.getOrThrow()
}
