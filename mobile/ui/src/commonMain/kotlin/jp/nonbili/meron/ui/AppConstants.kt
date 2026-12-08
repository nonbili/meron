package jp.nonbili.meron.ui

import androidx.compose.runtime.compositionLocalOf
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject

/** A color offered as a one-click swatch, labeled by `colors.<id>`. */
internal data class ColorPreset(
    val id: String,
    val hex: String,
)

/** A way to support development, labeled by `about.<id>`. */
internal data class DonateLink(
    val id: String,
    val url: String,
)

/** The project's links and color presets, which the core keeps for every
 *  app (meron-core/src/app/constants.json). Empty until the core has answered. */
internal data class AppConstants(
    val sourceUrl: String = "",
    val donate: List<DonateLink> = emptyList(),
    val colors: List<ColorPreset> = emptyList(),
)

internal val LocalAppConstants = compositionLocalOf { AppConstants() }

internal fun parseAppConstants(result: JsonObject): AppConstants {
    fun list(key: String) = (result[key] as? JsonArray).orEmpty().mapNotNull { it as? JsonObject }
    return AppConstants(
        sourceUrl = result.text("source_url"),
        donate = list("donate").map { DonateLink(it.text("id"), it.text("url")) },
        colors = list("colors").map { ColorPreset(it.text("id"), it.text("hex")) },
    )
}

/** Ask the core for the constants once it runs. Quiet on failure: the About
 *  dialog and color pickers go without them until the next start. */
internal suspend fun MeronMobileState.loadAppConstants() {
    if (!coreLoaded || appConstants.sourceUrl.isNotEmpty()) return
    runCatching { coreCall("app.constants") }
        .onSuccess { appConstants = parseAppConstants(it) }
        .onFailure { if (it is CancellationException) throw it }
}
