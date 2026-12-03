package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.requireCoreOk
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
import kotlin.io.encoding.Base64
import kotlin.io.encoding.ExperimentalEncodingApi

@Serializable
internal data class DeviceSyncStatus(
    val enabled: Boolean = false,
    @SerialName("device_name") val deviceName: String? = null,
    @SerialName("webdav_url") val url: String? = null,
    @SerialName("webdav_username") val username: String? = null,
    @SerialName("webdav_proxy") val proxy: String? = null,
    @SerialName("last_sync_ms") val lastSyncMs: Long? = null,
    @SerialName("last_error") val lastError: String? = null,
    @SerialName("error_kind") val errorKind: String? = null,
    @SerialName("waiting_for_confirmation") val waiting: Boolean = false,
    @SerialName("waiting_for") val waitingFor: String? = null,
    val removed: Boolean = false,
)

@Serializable
internal data class SyncScope(
    val all: Boolean = true,
    val accounts: Set<String> = emptySet(),
)

@Serializable
internal data class DeviceSyncChoices(
    val choices: JsonObject,
    @SerialName("forwarding_device") val forwardingDevice: String? = null,
) {
    val scope: SyncScope
        get() = choices["scope"]?.let { deviceSyncJson.decodeFromJsonElement(SyncScope.serializer(), it) } ?: SyncScope()

    fun withScope(scope: SyncScope): JsonObject = JsonObject(choices + ("scope" to deviceSyncJson.encodeToJsonElement(SyncScope.serializer(), scope)))
}

@Serializable
internal data class SyncDevice(
    @SerialName("device_id") val id: String,
    val name: String,
    val platform: String? = null,
    @SerialName("this_device") val thisDevice: Boolean,
    @SerialName("last_sync_ms") val lastSyncMs: Long? = null,
    val choices: JsonObject? = null,
    val pending: Boolean,
) {
    val label: String get() = name.ifBlank { id }
}

@Serializable
internal data class SyncDirectoryAccount(
    @SerialName("device_name") val deviceName: String,
    val id: String,
    val engine: String,
    val email: String,
    @SerialName("avatar_url") val avatarUrl: String = "",
) {
    val naturalId: String get() = if (engine == "rss") id else email.trim().lowercase().ifBlank { id }
}

@Serializable
internal data class DeviceSyncInvite(
    @SerialName("join_code") val code: String,
    @SerialName("expires_ms") val expiresMs: Long,
)

@Serializable
internal data class DeviceSyncApplied(
    val kinds: Set<String> = emptySet(),
    val accounts: Set<String> = emptySet(),
    val proxy: Boolean = false,
    @SerialName("feeds_refetched") val feedsRefetched: Set<String> = emptySet(),
)

internal enum class SyncCategory(
    val field: String,
    val label: String,
    val default: Boolean = true,
) {
    Mail("mail_accounts", "mailAccounts"),
    Preferences("account_prefs", "accountPrefs"),
    Passwords("passwords", "passwords", false),
    Dav("dav_accounts", "davAccounts"),
    Settings("settings", "appSettings"),
    Appearance("appearance", "appearance", false),
    Rules("rules", "rules"),
    Rss("rss", "rss"),
    Tasks("tasks", "tasks"),
    Events("events", "localEvents"),
    OpenPgp("openpgp", "openpgp"),
    OwnKeys("pgp_own", "pgpOwnKeys", false),
    ;

    val title get() = "sync.categories.$label"
    val hint get() = "sync.categories.${label}Hint"

    fun checked(choices: JsonObject): Boolean = (choices[field] as? JsonPrimitive)?.booleanOrNull ?: default

    fun available(choices: JsonObject): Boolean =
        when (this) {
            Preferences -> Mail.checked(choices) || Rss.checked(choices)
            Passwords -> Mail.checked(choices) || Dav.checked(choices) || Settings.checked(choices)
            Appearance -> Settings.checked(choices)
            OwnKeys -> OpenPgp.checked(choices)
            else -> true
        }

    fun effective(choices: JsonObject): Boolean = checked(choices) && available(choices)
}

internal fun syncChoiceWarnings(
    devices: List<SyncDevice>,
    local: JsonObject,
    locale: String,
): List<String> {
    val active =
        devices.filterNot { it.pending }.mapNotNull { device ->
            (if (device.thisDevice) local else device.choices)?.let { device.label to it }
        }
    return SyncCategory.entries.mapNotNull { category ->
        val names = active.filter { category.effective(it.second) }.map { it.first }
        if (names.isEmpty() || names.size == active.size) return@mapNotNull null
        val label = localizedString(locale, category.title)
        if (names.size == 1) {
            localizedString(locale, "sync.warnings.onlyOneDevice", mapOf("category" to label, "device" to names.single()))
        } else {
            val joined =
                if (names.size == 2) {
                    localizedString(locale, "sync.warnings.pair", mapOf("first" to names[0], "second" to names[1]))
                } else {
                    names.joinToString()
                }
            localizedString(locale, "sync.warnings.onlyBetween", mapOf("category" to label, "devices" to joined))
        }
    }
}

internal fun syncRelativeTime(
    lastMs: Long?,
    nowMs: Long,
    locale: String,
): String {
    if (lastMs == null || lastMs <= 0) return localizedString(locale, "sync.time.never")
    val minutes = (nowMs - lastMs).coerceAtLeast(0) / 60_000
    val (key, count) =
        when {
            minutes == 0L -> "justNow" to 0L
            minutes < 60 -> "minutesAgo" to minutes
            minutes < 1_440 -> "hoursAgo" to minutes / 60
            else -> "daysAgo" to minutes / 1_440
        }
    return localizedString(locale, "sync.time.$key", mapOf("count" to count))
}

internal fun syncErrorText(
    message: String,
    locale: String,
    kind: String? = null,
): String {
    val lower = message.lowercase()
    val key =
        when {
            kind == "auth" || "webdav sign-in failed" in lower -> "sync.webdav.authFailed"
            kind == "unreachable" || "can't reach the webdav server" in lower -> "sync.webdav.unreachable"
            "webdav password is required" in lower -> "sync.webdav.passwordRequired"
            "invalid webdav url" in lower -> "sync.webdav.invalidUrl"
            "invalid webdav username" in lower -> "sync.webdav.invalidUsername"
            "requires a sync folder" in lower -> "sync.join.requiresFolder"
            "webdav sync group folder not found" in lower -> "sync.webdav.folderNotFound"
            "sync invite has expired" in lower -> "sync.addDevice.expired"
            "invalid sync" in lower || "join code is too long" in lower -> "sync.join.invalidCode"
            else -> "sync.webdav.failed"
        }
    return localizedString(locale, key)
}

internal fun DeviceSyncStatus.line(
    nowMs: Long,
    locale: String,
): String =
    when {
        removed -> {
            localizedString(locale, "sync.status.removed")
        }

        lastError != null -> {
            syncErrorText(lastError, locale, errorKind)
        }

        waiting && !waitingFor.isNullOrBlank() -> {
            localizedString(locale, "sync.status.waitingFor", mapOf("device" to waitingFor))
        }

        waiting -> {
            localizedString(locale, "sync.status.waitingForConfirmation")
        }

        lastSyncMs != null -> {
            localizedString(locale, "sync.status.syncedAt", mapOf("time" to syncRelativeTime(lastSyncMs, nowMs, locale)))
        }

        else -> {
            localizedString(locale, "sync.status.notSyncedYet")
        }
    }

internal sealed interface SyncJoinLocation {
    data object Folder : SyncJoinLocation

    data class WebDav(
        val url: String,
        val username: String,
        val includesPassword: Boolean,
    ) : SyncJoinLocation
}

/** For connection details in the form. Core validates the invite before joining. */
@OptIn(ExperimentalEncodingApi::class)
internal fun syncJoinLocation(code: String): SyncJoinLocation? {
    val payload =
        code
            .trim()
            .takeIf { it.startsWith("meron1-") && it.length <= 16_391 }
            ?.removePrefix("meron1-") ?: return null
    return runCatching {
        val text =
            Base64.UrlSafe
                .withPadding(Base64.PaddingOption.ABSENT)
                .decode(payload)
                .decodeToString(throwOnInvalidSequence = true)
        val decoded = deviceSyncJson.parseToJsonElement(text).jsonObject
        val location = decoded.getValue("location").jsonObject

        fun JsonObject.string(key: String): String? = (get(key) as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull
        when (location.string("type")) {
            "folder" -> {
                SyncJoinLocation.Folder
            }

            "webdav" -> {
                SyncJoinLocation.WebDav(
                    location.string("url") ?: return null,
                    location.string("username") ?: return null,
                    !decoded.string("password").isNullOrEmpty(),
                )
            }

            else -> {
                null
            }
        }
    }.getOrNull()
}

internal val deviceSyncJson = Json { ignoreUnknownKeys = true }

internal fun AccountSummary.syncNaturalId(): String = if (accountSummaryIsRss(this)) id else email.trim().lowercase().ifBlank { id }

internal fun DeviceSyncChoices.includes(account: AccountSummary): Boolean {
    if (account.engine == "local") return false
    val category = if (accountSummaryIsRss(account)) SyncCategory.Rss else SyncCategory.Mail
    return category.checked(choices) && (scope.all || account.syncNaturalId() in scope.accounts)
}

@Serializable
private data class SyncDevices(
    val devices: List<SyncDevice>,
)

@Serializable
private data class SyncDirectory(
    val accounts: List<SyncDirectoryAccount>,
)

internal class DeviceSyncState(
    val core: MeronCore,
) {
    var status by mutableStateOf(DeviceSyncStatus())
        private set
    var configuration by mutableStateOf<DeviceSyncChoices?>(null)
        private set
    var devices by mutableStateOf(emptyList<SyncDevice>())
        private set
    var directory by mutableStateOf(emptyList<SyncDirectoryAccount>())
        private set
    var joinSummary by mutableStateOf<DeviceSyncApplied?>(null)
    var awaitingJoinSummary = false
    val applyLock = Mutex()

    private val refreshLock = Mutex()

    suspend inline fun <reified T> call(
        method: String,
        params: JsonObject = JsonObject(emptyMap()),
    ): T =
        withContext(ioDispatcher) {
            val envelope = requireCoreOk(core.invoke("sync.$method", params.toString()))
            val result = deviceSyncJson.parseToJsonElement(envelope).jsonObject.getValue("result")
            deviceSyncJson.decodeFromJsonElement<T>(result)
        }

    fun acceptStatus(next: DeviceSyncStatus) {
        status = next
        if (!next.enabled) {
            configuration = null
            devices = emptyList()
            directory = emptyList()
            joinSummary = null
            awaitingJoinSummary = false
        }
    }

    suspend fun refreshStatus() = acceptStatus(call("status"))

    suspend fun setChoices(params: JsonObject) {
        configuration = call("set_choices", params)
    }

    suspend fun refreshChoices() {
        configuration = call("get_choices")
    }

    suspend fun refreshDetails() =
        refreshLock.withLock {
            refreshStatus()
            if (!status.enabled) return@withLock
            refreshChoices()
            devices = readOrKeep(devices) { call<SyncDevices>("devices").devices }
            directory = readOrKeep(directory) { call<SyncDirectory>("accounts_directory").accounts }
        }

    fun takeApplied(applied: DeviceSyncApplied) {
        if ((awaitingJoinSummary && applied.kinds.isNotEmpty()) || applied.feedsRefetched.isNotEmpty()) {
            joinSummary = applied
            awaitingJoinSummary = false
        }
    }
}

internal suspend fun <T> readOrKeep(
    previous: T,
    read: suspend () -> T,
): T =
    try {
        read()
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        previous
    }
