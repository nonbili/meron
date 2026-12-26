package jp.nonbili.meron

import android.content.Context
import android.util.Log
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import jp.nonbili.meron.shared.backgroundRefreshUsesRssProtocol
import jp.nonbili.meron.shared.parseFolderListResponse
import jp.nonbili.meron.shared.shouldBackgroundRefreshAccount
import org.json.JSONObject
import java.util.concurrent.TimeUnit

private const val KEY_MANUAL_RUN = "jp.nonbili.meron.background_sync.MANUAL_RUN"
private const val TAG = "MeronBgSync"
private const val CHAT_CATCH_UP_SECONDS = 30
private const val MAX_RETRIES = 3

/** Redacted label for an account — a masked email, or the bare account id
 *  when there's no email. Never a secret (token/password). */
private fun accountLabel(account: JSONObject): String {
    val email = account.optString("email")
    return if (email.isNotBlank()) redactEmail(email) else account.optString("id")
}

private fun logEvent(
    context: Context,
    message: String,
    warning: Boolean = false,
) {
    if (warning) Log.w(TAG, message) else Log.i(TAG, message)
    AndroidSyncDiagnosticLog.appendRedacted(context, message)
}

class AndroidBackgroundSyncWorker(
    appContext: Context,
    workerParams: WorkerParameters,
) : CoroutineWorker(appContext, workerParams) {
    override suspend fun doWork(): Result {
        if (
            !inputData.getBoolean(KEY_MANUAL_RUN, false) &&
            !loadAppBoolean(applicationContext, BACKGROUND_SYNC_ENABLED_PREF, true)
        ) {
            logEvent(applicationContext, "background refresh skipped because background sync is disabled")
            return Result.success()
        }
        if (!MeronCoreNative.isLoaded()) return Result.success()
        MeronCoreNative.initJson(applicationContext.filesDir.absolutePath, MeronDbKey.get(applicationContext))

        val listResponse = JSONObject(MeronCoreNative.invokeJson(requestJson(1, "account.list")))
        val accounts =
            listResponse.optJSONObject("result")?.optJSONArray("accounts")
                ?: return Result.success()

        val runs = applicationContext.getSharedPreferences("meron_background_sync", Context.MODE_PRIVATE)
        // Tried again after a network error: only the accounts it was for.
        val onlyAccounts = if (runAttemptCount > 0) runs.getStringSet(retryKey(), null)?.toSet() else null
        val retryAccounts = mutableSetOf<String>()
        val failedAccounts = mutableSetOf<String>()
        val refreshedAccounts = mutableSetOf<String>()
        var refreshed = 0
        var skipped = 0
        var failed = 0
        for (index in 0 until accounts.length()) {
            val account = accounts.optJSONObject(index) ?: continue
            val accountId = account.optString("id")
            if (onlyAccounts != null && accountId !in onlyAccounts) continue
            val syncRequest = androidRefreshSyncRequest(account, id = index + 2L)
            if (syncRequest == null) {
                skipped += 1
                continue
            }
            when (
                GoogleAccountManagerAuth.mintAndPushToken(
                    applicationContext,
                    account.optString("id"),
                    requestId = index + 2L,
                )
            ) {
                GoogleAccountManagerAuth.TokenRefresh.Failed -> {
                    // Managed Gmail account whose token can no longer be minted;
                    // skip the doomed sync and report it so the user can reconnect.
                    logEvent(
                        applicationContext,
                        "${syncRequest.method} token refresh failed for account ${accountLabel(account)}",
                        warning = true,
                    )
                    failed += 1
                    failedAccounts += accountId
                    continue
                }

                GoogleAccountManagerAuth.TokenRefresh.TransientError -> {
                    // Network hiccup while minting; the sync would hit the same
                    // network, so try the account again later instead.
                    logEvent(
                        applicationContext,
                        "${syncRequest.method} token refresh hit a network error for account ${accountLabel(account)}",
                        warning = true,
                    )
                    retryAccounts += accountId
                    continue
                }

                GoogleAccountManagerAuth.TokenRefresh.NotNeeded,
                GoogleAccountManagerAuth.TokenRefresh.StillFresh,
                is GoogleAccountManagerAuth.TokenRefresh.Refreshed,
                -> {
                    Unit
                }
            }
            val syncResponse = JSONObject(MeronCoreNative.invokeJson(syncRequest.requestJson))
            if (syncResponse.has("error")) {
                val errorMessage = syncResponse.optJSONObject("error")?.optString("message") ?: ""
                // Log the error message (never the payload) so background failures
                // are diagnosable; the app is closed during periodic runs so
                // core's own log events don't reach the platform logger.
                logEvent(
                    applicationContext,
                    "${syncRequest.method} failed for account ${accountLabel(account)}: ${redactMessage(errorMessage)}",
                    warning = true,
                )
                if (isTransientNetworkError(errorMessage)) {
                    retryAccounts += accountId
                } else {
                    failed += 1
                    failedAccounts += accountId
                }
            } else {
                refreshed += 1
                refreshedAccounts += accountId
                syncResponse.optJSONObject("result")?.optJSONObject("new_messages")?.let { detail ->
                    AndroidNotificationService.notifyNewMail(applicationContext, detail)
                }
                if (syncRequest.method == "mail.sync") {
                    if (syncNotifyFolders(account, id = index + 2L)) retryAccounts += accountId
                }
            }
        }

        syncCalendarsAndTasks()
        // Their notifications come of the events this raises.
        val chats = invokeChat("chat.catchUp", JSONObject().put("seconds", CHAT_CATCH_UP_SECONDS))
        chats.optJSONObject("error")?.let {
            logEvent(applicationContext, "chat.catchUp failed: ${redactMessage(it.optString("message"))}", warning = true)
        }

        logEvent(
            applicationContext,
            "background refresh done: refreshed=$refreshed skipped=$skipped failed=$failed retry=${retryAccounts.size}",
        )
        AndroidUnreadWidget.refreshAsync(applicationContext)
        // These syncs ran as direct core calls, which no listener sees; mail
        // read or removed elsewhere comes off the shade here.
        AndroidNotificationService.reconcileNewMail(applicationContext)
        // Those already told about, less any that work again.
        val toldFailing = runs.getStringSet(TOLD_FAILING, null).orEmpty() - refreshedAccounts
        runs
            .edit()
            .putStringSet(TOLD_FAILING, toldFailing + failedAccounts)
            .apply { if (retryAccounts.isEmpty()) remove(retryKey()) else putStringSet(retryKey(), retryAccounts) }
            .commit()
        if (
            shouldNotifyRefreshComplete(
                manualRun = inputData.getBoolean(KEY_MANUAL_RUN, false),
                newlyFailed = (failedAccounts - toldFailing).size,
            )
        ) {
            AndroidNotificationService.notifyRefreshComplete(applicationContext, refreshed = refreshed, skipped = skipped, failed = failed)
        }
        // Not without end: until it is done, no scheduled refresh of the others
        // starts either.
        return if (retryAccounts.isNotEmpty() && runAttemptCount < MAX_RETRIES) {
            Log.i(TAG, "retrying background refresh due to transient network error")
            Result.retry()
        } else {
            Result.success()
        }
    }

    // The scheduled and the asked-for refresh are works of their own.
    private fun retryKey(): String = if (inputData.getBoolean(KEY_MANUAL_RUN, false)) "retry_manual" else "retry_periodic"

    /**
     * Synced calendars and task lists, as the app's foreground poll keeps
     * them: CalDAV accounts with an interval (not those set to sync only when
     * asked), and Google Tasks while Tasks is on. Their events then alert
     * while the app is closed. Failures are logged; the accounts record them.
     */
    private fun syncCalendarsAndTasks() {
        val calendar = loadAppBoolean(applicationContext, CALENDAR_ENABLED_PREF, false)
        val tasks = loadAppBoolean(applicationContext, TASKS_ENABLED_PREF, false)
        if (!calendar && !tasks) return
        // Only accounts whose interval has run out, as the foreground poll keeps them.
        val automatic = JSONObject().put("automatic", true).put("due", true)
        for ((id, method) in listOf(9_000L to "caldav.sync", 9_001L to "googleTasks.sync")) {
            if (method == "googleTasks.sync" && !tasks) continue
            val response = JSONObject(MeronCoreNative.invokeJson(requestJson(id, method, automatic)))
            // A call that failed, or accounts that did (recorded on them too).
            val error =
                response.optJSONObject("error")?.optString("message").orEmpty().ifEmpty {
                    response.optJSONObject("result")?.optString("error").orEmpty()
                }
            if (error.isNotEmpty()) {
                logEvent(applicationContext, "$method failed: ${redactMessage(error)}", warning = true)
            }
        }
    }

    /**
     * Sync the folders the user opted in to notifications, after the account's
     * inbox sync refreshed the folder list. Failures are logged without failing
     * the account, whose inbox did refresh. Returns whether one looked transient.
     */
    private fun syncNotifyFolders(
        account: JSONObject,
        id: Long,
    ): Boolean {
        val accountId = account.optString("id")
        val listParams = JSONObject().put("account_id", accountId)
        val folders =
            parseFolderListResponse(MeronCoreNative.invokeJson(requestJson(id, "mail.folderList", listParams)))
                .filter { it.notify && !it.name.equals("inbox", ignoreCase = true) }
        var transient = false
        for (folder in folders) {
            val response =
                JSONObject(MeronCoreNative.invokeJson(requestJson(id, "mail.sync", notifyFolderSyncParams(accountId, folder.name))))
            if (response.has("error")) {
                val errorMessage = response.optJSONObject("error")?.optString("message") ?: ""
                logEvent(
                    applicationContext,
                    "mail.sync of an opted-in folder failed for account ${accountLabel(account)}: ${redactMessage(errorMessage)}",
                    warning = true,
                )
                transient = transient || isTransientNetworkError(errorMessage)
            } else {
                response.optJSONObject("result")?.optJSONObject("new_messages")?.let { detail ->
                    AndroidNotificationService.notifyNewMail(applicationContext, detail)
                }
            }
        }
        return transient
    }
}

/** `mail.sync` params for one opted-in folder; the inbox sync already listed folders. */
internal fun notifyFolderSyncParams(
    accountId: String,
    folder: String,
): JSONObject =
    JSONObject()
        .put("account_id", accountId)
        .put("folder_id", folder)
        .put("limit", 50)
        .put("folders", false)

internal fun isTransientNetworkError(message: String): Boolean {
    val lower = message.lowercase()
    return lower.contains("tcp connect") ||
        lower.contains("dial tcp") ||
        lower.contains("timeout") ||
        lower.contains("timed out") ||
        lower.contains("network is unreachable") ||
        lower.contains("connection refused") ||
        lower.contains("connection reset") ||
        lower.contains("connection abort") ||
        lower.contains("broken pipe") ||
        lower.contains("failed to lookup address") ||
        lower.contains("no address associated with hostname")
}

/** Accounts the user was told keep failing, so that it is said once. */
private const val TOLD_FAILING = "told_failing"

internal fun shouldNotifyRefreshComplete(
    manualRun: Boolean,
    newlyFailed: Int,
): Boolean = manualRun || newlyFailed > 0

internal data class AndroidRefreshSyncRequest(
    val method: String,
    val params: JSONObject,
    val requestJson: String,
)

internal fun androidRefreshSyncRequest(
    account: JSONObject,
    id: Long,
): AndroidRefreshSyncRequest? {
    val accountId = account.optString("id")
    if (!shouldBackgroundRefreshAccount(
            accountId = accountId,
            paused = account.optBoolean("paused"),
            needsReconnect = account.optBoolean("needs_reconnect"),
        )
    ) {
        return null
    }

    val usesRssProtocol =
        backgroundRefreshUsesRssProtocol(
            engine = account.optString("engine"),
            provider = account.optString("provider"),
            authType = account.optString("auth_type"),
        )
    val syncParams =
        if (usesRssProtocol) {
            JSONObject().put("account_id", accountId)
        } else {
            JSONObject()
                .put("account_id", accountId)
                .put("folder_id", "inbox")
                .put("limit", 50)
                .put("folders", true)
        }
    val syncMethod = if (usesRssProtocol) "rss.sync" else "mail.sync"
    return AndroidRefreshSyncRequest(
        method = syncMethod,
        params = syncParams,
        requestJson = requestJson(id, syncMethod, syncParams),
    )
}

object AndroidBackgroundSyncScheduler {
    private const val PERIODIC_WORK_NAME = "meron-background-sync"
    private const val ONCE_WORK_NAME = "meron-background-sync-once"

    fun sync(
        context: Context,
        enabled: Boolean,
    ) {
        if (enabled) {
            schedule(context)
        } else {
            cancel(context)
        }
    }

    fun schedule(context: Context) {
        val request =
            PeriodicWorkRequestBuilder<AndroidBackgroundSyncWorker>(15, TimeUnit.MINUTES)
                .setConstraints(networkConstraints())
                .build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(
            PERIODIC_WORK_NAME,
            ExistingPeriodicWorkPolicy.UPDATE,
            request,
        )
    }

    fun cancel(context: Context) {
        WorkManager.getInstance(context).cancelUniqueWork(PERIODIC_WORK_NAME)
    }

    fun runOnce(context: Context) {
        val request =
            OneTimeWorkRequestBuilder<AndroidBackgroundSyncWorker>()
                .setConstraints(networkConstraints())
                .setInputData(workDataOf(KEY_MANUAL_RUN to true))
                .build()
        WorkManager.getInstance(context).enqueueUniqueWork(
            ONCE_WORK_NAME,
            ExistingWorkPolicy.REPLACE,
            request,
        )
    }

    private fun networkConstraints(): Constraints =
        Constraints
            .Builder()
            .setRequiredNetworkType(NetworkType.CONNECTED)
            .build()
}

private fun requestJson(
    id: Long,
    method: String,
    params: JSONObject = JSONObject(),
): String =
    JSONObject()
        .put("id", id)
        .put("method", method)
        .put("params", params)
        .toString()
