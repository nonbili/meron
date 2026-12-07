package jp.nonbili.meron.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.isUnspecified
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.round

// How large text is drawn: the app as a whole, and message bodies on top of it.
//
// Desktop (desktop/frontend/src/lib/fonts.ts) also picks font families. That
// doesn't port: there is no installed-font list here, and the families Compose
// offers without bundling one are the platform's own generics, so a family
// setting could only trade the system font for its serif or monospace sibling.
//
// The app text size multiplies the system font scale for this app alone, the
// way desktop's scales its root font size: every `sp` follows it, so it reaches
// the thread list, the chrome and plain-text bodies alike. The message text size
// applies to bodies on top. Message bodies a WebView renders follow both through
// the density too: see MailWebViewFollowsSystemFontScale.

const val DEFAULT_APP_FONT_SCALE = 100

/**
 * The sizes the app text slider snaps to, as a percentage of the default.
 * Narrower than desktop's 150%: a phone's rows, chips and bars are sized for
 * the system's own large text sizes, and this multiplies those.
 */
val APP_FONT_SCALE_STEPS = listOf(80, 90, 100, 110, 120, 130)

/** Snap a stored or slid app text scale onto the nearest step. */
fun coerceAppFontScale(value: Int): Int = APP_FONT_SCALE_STEPS.minBy { abs(it - value) }

/** The app text size, as a percentage of the default. */
val LocalAppFontScale = staticCompositionLocalOf { DEFAULT_APP_FONT_SCALE }

/**
 * The platform's own font scale, read once at the root before
 * [ProvideAppFontScale] multiplies it, so a nested call scales from the system
 * value rather than compounding on an already scaled one.
 */
private val LocalSystemFontScale = staticCompositionLocalOf<Float?> { null }

/**
 * Draw [content] at the app text size. The theme applies it at the root, but
 * dialogs, menus and sheets compose in a window of their own whose density is
 * the platform's again, so their content goes through this too (see
 * ScaledPopups.kt). On Android the combined scale still runs through Compose's
 * non-linear font curve, because [Density] derives sp conversion from
 * `fontScale`.
 */
@Composable
fun ProvideAppFontScale(content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val systemFontScale = LocalSystemFontScale.current ?: density.fontScale
    val fontScale = systemFontScale * coerceAppFontScale(LocalAppFontScale.current) / 100f
    CompositionLocalProvider(
        LocalSystemFontScale provides systemFontScale,
        LocalDensity provides Density(density.density, fontScale),
        content = content,
    )
}

const val DEFAULT_MESSAGE_FONT_SCALE = 100

/** Base size message bodies render at before any scaling, in CSS pixels. */
const val MESSAGE_HTML_BASE_PX = 16.0

/**
 * The sizes the message text slider snaps to, as a percentage of the default.
 * Narrower at the top than desktop's 400%: a phone body is already laid out at
 * the screen's width, so past roughly double size the mail reflows into a
 * column of single words.
 */
val MESSAGE_FONT_SCALE_STEPS = listOf(80, 90, 100, 115, 130, 150, 175, 200)

/** Snap a stored or slid scale onto the nearest step. */
fun coerceMessageFontScale(value: Int): Int = MESSAGE_FONT_SCALE_STEPS.minBy { abs(it - value) }

/** A CSS pixel size scaled by [scale] percent, rounded to a tenth. */
internal fun scaledCssPx(
    basePx: Double,
    scale: Int,
): String {
    val scaled = round(basePx * coerceMessageFontScale(scale) / 10.0) / 10.0
    return if (scaled == floor(scaled)) "${scaled.toInt()}px" else "${scaled}px"
}

private fun TextUnit.scaledBy(scale: Int): TextUnit = if (isUnspecified) this else this * (coerceMessageFontScale(scale) / 100f)

/**
 * [base] at the reading size the user picked. The plain-text counterpart of the
 * stylesheet the WebView bodies get, so a text-only mail and an HTML one read
 * at the same size.
 */
@Composable
@ReadOnlyComposable
internal fun messageBodyTextStyle(base: TextStyle): TextStyle = messageBodyTextStyle(base, LocalMessageFontScale.current)

/** [messageBodyTextStyle] at an explicit scale, for the settings preview. */
internal fun messageBodyTextStyle(
    base: TextStyle,
    scale: Int,
): TextStyle =
    base.copy(
        fontSize = base.fontSize.scaledBy(scale),
        lineHeight = base.lineHeight.scaledBy(scale),
    )
