package jp.nonbili.meron

import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.util.TypedValue
import android.widget.RemoteViews
import jp.nonbili.meron.ui.AndroidAppPreferences
import jp.nonbili.meron.ui.AppTheme
import jp.nonbili.meron.ui.loadCustomThemes
import jp.nonbili.meron.ui.loadThemeChoice
import jp.nonbili.meron.ui.widgetThemeColors

/** Where a widget takes its colors from. */
internal enum class WidgetColors(
    val storageValue: String,
) {
    /** The widgets' own light and dark colors, switching with the system. */
    System("system"),
    Light("light"),
    Dark("dark"),

    /** The app's theme, or its light and dark picks when it matches the system. */
    App("app"),

    /** The system's wallpaper palette (Material You): Android 12 and later. */
    Wallpaper("wallpaper"),
    ;

    companion object {
        /** The choices this device can paint. */
        val available: List<WidgetColors>
            get() = entries.filter { it != Wallpaper || Build.VERSION.SDK_INT >= Build.VERSION_CODES.S }

        fun fromStorage(value: String?): WidgetColors = entries.firstOrNull { it.storageValue == value } ?: System
    }
}

/** Widget text size, as a percentage of the layouts' own. */
internal const val DEFAULT_WIDGET_TEXT_SCALE = 100
internal val WIDGET_TEXT_SCALES = 80..160
internal const val WIDGET_TEXT_SCALE_STEP = 10

internal fun widgetTextScale(value: Int): Int = value.coerceIn(WIDGET_TEXT_SCALES.first, WIDGET_TEXT_SCALES.last)

/** One appearance's colors, as ARGB. */
internal data class WidgetPalette(
    val background: Int,
    val foreground: Int,
    val secondary: Int,
    val overdue: Int,
)

/** How a widget paints: a palette for the system's light appearance and one
 *  for its dark one (the same twice for a fixed pick), and a text scale. */
internal class WidgetStyle(
    private val light: WidgetPalette,
    private val dark: WidgetPalette,
    private val systemDark: Boolean,
    private val textScale: Int,
) {
    fun palette(dark: Boolean): WidgetPalette = if (dark) this.dark else light

    fun background(
        views: RemoteViews,
        id: Int = R.id.widget_background,
    ) = color(views, id, "setColorFilter") { background }

    fun icon(
        views: RemoteViews,
        id: Int,
        pick: WidgetPalette.() -> Int,
    ) = color(views, id, "setColorFilter", pick)

    fun text(
        views: RemoteViews,
        id: Int,
        sizeSp: Float,
        pick: WidgetPalette.() -> Int,
    ) {
        color(views, id, "setTextColor", pick)
        views.setTextViewTextSize(id, TypedValue.COMPLEX_UNIT_SP, sizeSp * textScale / 100f)
    }

    /** From Android 12 the host picks the light or dark color as it draws,
     *  so the widget follows the system without a redraw. Before that the
     *  color is picked now, and a switch shows at the next redraw. Every view
     *  is set every time, even where the layout's own color would match: the
     *  host reapplies updates onto its existing views, so a color left out
     *  would keep whatever an earlier setting painted. */
    fun color(
        views: RemoteViews,
        id: Int,
        method: String,
        pick: WidgetPalette.() -> Int,
    ) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            views.setColorInt(id, method, light.pick(), dark.pick())
        } else {
            views.setInt(id, method, palette(systemDark).pick())
        }
    }

    companion object {
        fun of(
            context: Context,
            colors: WidgetColors,
            textScale: Int,
        ): WidgetStyle {
            val systemDark =
                context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
            val light = layoutPalette(context, dark = false)
            val dark = layoutPalette(context, dark = true)
            val (forLight, forDark) =
                when (colors) {
                    WidgetColors.System -> light to dark
                    WidgetColors.Light -> light to light
                    WidgetColors.Dark -> dark to dark
                    WidgetColors.App -> appPalettes(context, light, dark)
                    WidgetColors.Wallpaper -> wallpaperPalette(context, false, light) to wallpaperPalette(context, true, dark)
                }
            return WidgetStyle(forLight, forDark, systemDark, widgetTextScale(textScale))
        }

        /** The layouts' colors (widget_colors.xml) for one appearance. */
        private fun layoutPalette(
            context: Context,
            dark: Boolean,
        ): WidgetPalette {
            val config =
                Configuration(context.resources.configuration).apply {
                    uiMode = (uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or
                        if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
                }
            val themed = context.createConfigurationContext(config)
            return WidgetPalette(
                background = themed.getColor(R.color.widget_background),
                foreground = themed.getColor(R.color.widget_foreground),
                secondary = themed.getColor(R.color.widget_foreground_secondary),
                overdue = themed.getColor(R.color.widget_overdue),
            )
        }

        /** The app's theme as it paints with the system light and dark. Read
         *  on every redraw, and leaving the app redraws, so a new pick shows
         *  once the app is closed. */
        private fun appPalettes(
            context: Context,
            light: WidgetPalette,
            dark: WidgetPalette,
        ): Pair<WidgetPalette, WidgetPalette> {
            val prefs = AndroidAppPreferences(context, APP_PREFS)
            val choice = loadThemeChoice(prefs, loadCustomThemes(prefs))

            fun paletteOf(theme: AppTheme): WidgetPalette {
                val base = if (theme.isDark) dark else light
                val colors = widgetThemeColors(theme) ?: return wallpaperPalette(context, theme.isDark, base)
                return base.copy(background = colors.background, foreground = colors.foreground, secondary = colors.secondary)
            }
            return paletteOf(choice.resolve(systemDark = false)) to paletteOf(choice.resolve(systemDark = true))
        }

        /** The wallpaper palette's surface and text tones, as Material You
         *  widgets use them; [fallback] without one. Read on every redraw. */
        private fun wallpaperPalette(
            context: Context,
            dark: Boolean,
            fallback: WidgetPalette,
        ): WidgetPalette {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return fallback
            return if (dark) {
                fallback.copy(
                    background = context.getColor(android.R.color.system_neutral2_900),
                    foreground = context.getColor(android.R.color.system_neutral1_50),
                    secondary = context.getColor(android.R.color.system_neutral2_200),
                )
            } else {
                fallback.copy(
                    background = context.getColor(android.R.color.system_neutral2_50),
                    foreground = context.getColor(android.R.color.system_neutral1_900),
                    secondary = context.getColor(android.R.color.system_neutral2_700),
                )
            }
        }

        private const val APP_PREFS = "meron_app"
    }
}
