package jp.nonbili.meron.ui

import androidx.compose.ui.graphics.ImageBitmap
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull

/** Telegram's are at most 64 KB packed, and a few hundred unpacked. */
internal const val LARGEST_DRAWING = 8 * 1024 * 1024

/** How deep a drawing's parts may lie in each other. The players go down into
 *  them by recursion, and one that runs out of stack takes the app with it. */
private const val DEEPEST_DRAWING = 100

/** The same for layers that hold others, which refer to each other instead. */
private const val DEEPEST_LAYERS = 30

/** How many shapes a drawing may come to, with all that is repeated. */
private const val MOST_SHAPES = 200_000.0

/** A Lottie drawing, ready to be drawn. Not for two threads at once. */
internal interface StickerDrawing {
    val seconds: Double

    /** Draws how it looks at [progress], from 0 to 1. The picture holds until
     *  two more have been drawn. */
    fun draw(
        progress: Float,
        width: Int,
        height: Int,
    ): ImageBitmap
}

/** Opens a drawing, or throws. */
internal expect fun openStickerDrawing(json: String): StickerDrawing

/** Unpacks gzip, or throws, also once it comes to more than [limit] bytes. */
internal expect fun gunzip(
    bytes: ByteArray,
    limit: Int,
): ByteArray

/** The Lottie drawing in a sticker's file, which Telegram packs with gzip.
 *  Throws for one that isn't to be drawn. */
internal fun stickerDrawingJson(file: ByteArray): String {
    val packed = file.size > 2 && file[0] == 0x1f.toByte() && file[1] == 0x8b.toByte()
    val bytes = if (packed) gunzip(file, LARGEST_DRAWING) else file
    require(bytes.size <= LARGEST_DRAWING) { "The sticker is too large" }
    val json = bytes.decodeToString()
    require(jsonDepth(json) <= DEEPEST_DRAWING) { "The sticker is too deep" }
    val drawing = Json.parseToJsonElement(json) as? JsonObject
    require(drawing != null && isSelfContained(drawing)) { "The sticker needs other files" }
    require(shapesIn(drawing) <= MOST_SHAPES) { "The sticker takes too long to draw" }
    return json
}

/** Found without going down into it. */
private fun jsonDepth(json: String): Int {
    var depth = 0
    var deepest = 0
    var quoted = false
    var at = 0
    while (at < json.length) {
        when (json[at]) {
            '\\' -> if (quoted) at++
            '"' -> quoted = !quoted
            '{', '[' -> if (!quoted) deepest = maxOf(deepest, ++depth)
            '}', ']' -> if (!quoted) depth--
        }
        at++
    }
    return deepest
}

/**
 * Whether a drawing is all lines and shapes, as Telegram's are. Lottie's can
 * name pictures, sounds and fonts to be fetched from anywhere, which would tell
 * the sender when it is looked at.
 */
private fun isSelfContained(drawing: JsonObject): Boolean {
    if (drawing["layers"] !is JsonArray || "fonts" in drawing || "chars" in drawing) return false
    val assets = drawing["assets"] ?: return true
    return assets is JsonArray && assets.all { (it as? JsonObject)?.get("layers") is JsonArray }
}

/** What layers come to, with all they hold. */
private class Held(
    val shapes: Double,
    val depth: Int,
)

/**
 * How many shapes are drawn, at most: a small file can ask for billions, by
 * repeating a shape, or layers that hold others that hold others. A drawing
 * can't be stopped halfway, so this is found before it is begun. Throws if
 * layers hold, or follow, others too deep.
 */
private fun shapesIn(drawing: JsonObject): Double {
    val assets =
        (drawing["assets"] as? JsonArray)
            .orEmpty()
            .filterIsInstance<JsonObject>()
            .associateBy { (it["id"] as? JsonPrimitive)?.contentOrNull }
    val known = mutableMapOf<String, Held>()

    fun held(
        by: JsonObject,
        level: Int,
    ): Held {
        require(level <= DEEPEST_LAYERS) { "The sticker's layers are too deep" }
        val layers = (by["layers"] as JsonArray).filterIsInstance<JsonObject>()
        requireShortChains(layers)
        var shapes = 0.0
        var depth = 0
        for (layer in layers) {
            shapes += 1.0 + shapesOf(layer["shapes"])
            val id = (layer["refId"] as? JsonPrimitive)?.contentOrNull ?: continue
            val asset = assets[id] ?: continue
            // One that holds itself never ends, and so gets too deep.
            val inner = known[id] ?: held(asset, level + 1).also { known[id] = it }
            shapes += inner.shapes
            depth = maxOf(depth, inner.depth)
        }
        // Those known already were counted from elsewhere.
        require(level + depth <= DEEPEST_LAYERS) { "The sticker's layers are too deep" }
        return Held(shapes, depth + 1)
    }
    return held(drawing, 1).shapes
}

/** Throws if a layer moves along with another, that one with the next, and so
 *  on for too long, or in a circle. */
private fun requireShortChains(layers: List<JsonObject>) {
    fun number(
        layer: JsonObject,
        key: String,
    ) = (layer[key] as? JsonPrimitive)?.doubleOrNull

    val parents = layers.associate { number(it, "ind") to number(it, "parent") }
    for (layer in layers) {
        var parent = number(layer, "parent")
        var length = 0
        while (parent != null) {
            require(++length <= DEEPEST_DRAWING) { "The sticker's layers follow too many others" }
            parent = parents[parent]
        }
    }
}

private fun shapesOf(list: JsonElement?): Double {
    var shapes = 0.0
    for (shape in (list as? JsonArray).orEmpty()) {
        val fields = shape as? JsonObject ?: continue
        when ((fields["ty"] as? JsonPrimitive)?.contentOrNull) {
            "gr" -> shapes += 1.0 + shapesOf(fields["it"])

            // Repeats all that comes before it.
            "rp" -> shapes *= maxOf(1.0, largestIn(fields["c"]))

            "sr" -> shapes += 1.0 + largestIn(fields["pt"])

            else -> shapes += 1.0
        }
    }
    return shapes
}

/** The largest a value gets to be, which may change as the drawing moves. */
private fun largestIn(value: JsonElement?): Double =
    when (value) {
        is JsonPrimitive -> value.doubleOrNull ?: 0.0
        is JsonArray -> value.maxOfOrNull(::largestIn) ?: 0.0
        is JsonObject -> value.values.maxOfOrNull(::largestIn) ?: 0.0
        null -> 0.0
    }
