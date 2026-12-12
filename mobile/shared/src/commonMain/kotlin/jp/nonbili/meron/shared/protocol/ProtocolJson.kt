package jp.nonbili.meron.shared.protocol

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

/**
 * How mobile reads the protocol types generated from meron-core (see
 * Protocol.kt). Fields a newer core adds are skipped, and a null where a value
 * belongs falls back to the field's default, as a missing field does.
 */
internal val protocolJson =
    Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

/** [json] read as a [T], or null when it is not one. */
internal inline fun <reified T> decodeProtocol(json: String): T? = runCatching { protocolJson.decodeFromString<T>(json) }.getOrNull()

internal inline fun <reified T> JsonObject.decodeProtocol(): T? = runCatching { protocolJson.decodeFromJsonElement<T>(this) }.getOrNull()

/**
 * A core response [json] as an object, whether a bare result or the whole
 * `{"id":…,"result":…}` reply; null when it is not one.
 */
internal fun protocolResponse(json: String): JsonObject? =
    runCatching {
        val response = protocolJson.parseToJsonElement(json).jsonObject
        response["result"] as? JsonObject ?: response
    }.getOrNull()

/**
 * The items of this response's [key] list, each read as a [T]. One that is not
 * a [T] is left out rather than losing the others with it.
 */
internal inline fun <reified T> JsonObject.decodeItems(key: String): List<T> =
    (this[key] as? JsonArray)
        ?.mapNotNull { item -> runCatching { protocolJson.decodeFromJsonElement<T>(item) }.getOrNull() }
        .orEmpty()

/** The items of the [key] list in a core response [json]; see [decodeItems]. */
internal inline fun <reified T> decodeProtocolList(
    json: String,
    key: String,
): List<T> = protocolResponse(json)?.decodeItems<T>(key).orEmpty()

/** This response's [key] string, or null when it has none. */
internal fun JsonObject.stringField(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

/** This response's [key] whole number, or null when it has none. */
internal fun JsonObject.longField(key: String): Long? = (this[key] as? JsonPrimitive)?.takeUnless { it.isString }?.longOrNull

/** This response's [key] true or false, or null when it has none. */
internal fun JsonObject.booleanField(key: String): Boolean? = (this[key] as? JsonPrimitive)?.takeUnless { it.isString }?.booleanOrNull

/** The word the core sends for the enum value [value], such as `no_key`. */
internal inline fun <reified T : Enum<T>> wireName(value: T): String = protocolJson.encodeToJsonElement(value).jsonPrimitive.content
