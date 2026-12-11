package jp.nonbili.meron.shared.protocol

import kotlinx.serialization.json.Json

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
