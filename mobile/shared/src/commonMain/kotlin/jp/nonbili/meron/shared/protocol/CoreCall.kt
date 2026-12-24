package jp.nonbili.meron.shared.protocol

import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.requireCoreOk
import kotlinx.serialization.json.Json

/** A required field that equals its Kotlin default still has to be sent. */
private val paramsJson = Json { encodeDefaults = true }

/** Has the core run [command]. Throws what the core says went wrong. Blocks on
 *  some hosts, so never call it on the main thread. */
suspend fun <P, R> MeronCore.call(
    command: CoreCommand<P, R>,
    params: P,
): R {
    val answer = requireCoreOk(invoke(command.name, paramsJson.encodeToString(command.params, params)))
    val result = checkNotNull(protocolResponse(answer)) { "${command.name}: no answer" }
    return protocolJson.decodeFromJsonElement(command.result, result)
}
