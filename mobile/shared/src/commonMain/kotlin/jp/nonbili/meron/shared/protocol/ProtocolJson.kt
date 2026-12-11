package jp.nonbili.meron.shared.protocol

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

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

/**
 * The items of the [key] list in a core response [json], whether a bare result
 * or the whole `{"id":…,"result":…}` reply, each read as a [T]. One that is not
 * a [T] is left out rather than losing the others with it.
 */
internal inline fun <reified T> decodeProtocolList(
    json: String,
    key: String,
): List<T> =
    runCatching {
        val response = protocolJson.parseToJsonElement(json).jsonObject
        (response[key] ?: response["result"]?.jsonObject?.get(key))?.jsonArray
    }.getOrNull()
        ?.mapNotNull { item -> runCatching { protocolJson.decodeFromJsonElement<T>(item) }.getOrNull() }
        .orEmpty()

/** The word the core sends for the enum value [value], such as `no_key`. */
internal inline fun <reified T : Enum<T>> wireName(value: T): String = protocolJson.encodeToJsonElement(value).jsonPrimitive.content
