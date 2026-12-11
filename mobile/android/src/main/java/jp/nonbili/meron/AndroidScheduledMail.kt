package jp.nonbili.meron

import android.content.Context
import android.util.Log
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.await
import androidx.work.workDataOf
import jp.nonbili.meron.shared.MobileCommand
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.TimeUnit

private const val CHECK_WORK = "meron-scheduled-mail-check"
internal const val SCHEDULED_MAIL_DEADLINE_TAG = "meron-scheduled-mail-deadline"
private const val DEADLINE = "deadline"
private const val RETRY_SECONDS = 30
private val scheduledMailMutex = Mutex()
private val connected = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()
private val attentionStatuses = setOf("failed", "uncertain", "partial", "cancelled", "orphaned", "unsaved")

internal object AndroidScheduledMail {
    fun refresh(context: Context) {
        val request = OneTimeWorkRequestBuilder<AndroidScheduledMailWorker>().build()
        // Check work only plans deadlines. SMTP always belongs to separate
        // network-constrained work, so a fresh check can replace an old one.
        WorkManager.getInstance(context).enqueueUniqueWork(CHECK_WORK, ExistingWorkPolicy.REPLACE, request)
    }

    suspend fun planDeadline(
        context: Context,
        deadline: Long?,
        currentWorkId: UUID,
    ) {
        val manager = WorkManager.getInstance(context)
        val request =
            deadline?.let {
                OneTimeWorkRequestBuilder<AndroidScheduledMailWorker>()
                    .setInitialDelay((it - scheduledMailNow()).coerceAtLeast(0), TimeUnit.SECONDS)
                    .setConstraints(connected)
                    .setInputData(workDataOf(DEADLINE to it))
                    .addTag(SCHEDULED_MAIL_DEADLINE_TAG)
                    .build()
            }
        // Persist the replacement before cancelling older jobs. A worker
        // that released our mutex can still be RUNNING in WorkManager.
        if (request != null) manager.enqueue(request).await()
        for (work in manager.getWorkInfosByTagFlow(SCHEDULED_MAIL_DEADLINE_TAG).first()) {
            if (work.id != currentWorkId && work.id != request?.id && !work.state.isFinished) {
                manager.cancelWorkById(work.id).await()
            }
        }
    }
}

private fun scheduledMailNow(): Long = System.currentTimeMillis() / 1000

internal fun nextScheduledMailWake(
    next: Long?,
    runFailed: Boolean,
    now: Long,
): Long? = if (runFailed || (next != null && next <= now)) now + RETRY_SECONDS else next

internal suspend fun preparedScheduledMailAccounts(
    accounts: List<String>,
    refresh: suspend (String) -> GoogleAccountManagerAuth.TokenRefresh,
): List<String> = accounts.filter { refresh(it) != GoogleAccountManagerAuth.TokenRefresh.TransientError }

class AndroidScheduledMailWorker(
    appContext: Context,
    workerParams: WorkerParameters,
) : CoroutineWorker(appContext, workerParams) {
    override suspend fun doWork(): Result =
        withContext(Dispatchers.IO) {
            scheduledMailMutex.withLock {
                try {
                    processQueue()
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    Log.w("MeronScheduledMail", "Queue check failed (${error.javaClass.simpleName})")
                    Result.retry()
                }
            }
        }

    private suspend fun processQueue(): Result {
        if (!MeronCoreNative.isLoaded()) return Result.failure()
        val init =
            JSONObject(MeronCoreNative.initJson(applicationContext.filesDir.absolutePath, MeronDbKey.get(applicationContext)))
        if (init.has("error")) return Result.retry()
        val queue = invoke(MobileCommand.ScheduledNext)
        updateAttention(queue)
        val next = queue.deadline()
        if (next == null) {
            AndroidScheduledMail.planDeadline(applicationContext, null, id)
            return Result.success()
        }
        val wakeAt = inputData.getLong(DEADLINE, -1)
        if (wakeAt == -1L || next > scheduledMailNow()) {
            AndroidScheduledMail.planDeadline(applicationContext, next, id)
            return Result.success()
        }

        val accounts = queue.getJSONArray("due_accounts")
        val prepared =
            preparedScheduledMailAccounts(List(accounts.length()) { accounts.getString(it) }) { account ->
                GoogleAccountManagerAuth.mintAndPushToken(applicationContext, account, skipIfFresh = true)
            }
        val result = invoke(MobileCommand.ScheduledRun, JSONObject().put("accounts", JSONArray(prepared)))
        AndroidNotificationService.notifyScheduledMailSent(applicationContext, result.sentMessages())
        updateAttention(result)
        val runFailed = !result.isNull("run_error")
        if (runFailed) {
            Log.w("MeronScheduledMail", "Queue processing failed")
        }
        val following = nextScheduledMailWake(result.deadline(), runFailed, scheduledMailNow())
        AndroidScheduledMail.planDeadline(applicationContext, following, id)
        return Result.success()
    }

    private fun invoke(
        method: String,
        params: JSONObject = JSONObject(),
    ): JSONObject {
        val request = JSONObject().put("id", 1).put("method", method).put("params", params)
        return JSONObject(MeronCoreNative.invokeJson(request.toString())).getJSONObject("result")
    }

    private fun updateAttention(result: JSONObject) {
        val fingerprints = if (result.getBoolean("needs_attention")) attentionFingerprints() else emptySet()
        AndroidNotificationService.updateScheduledMailAttention(applicationContext, fingerprints)
    }

    private fun attentionFingerprints(): Set<String> {
        val items = invoke(MobileCommand.ScheduledList).getJSONArray("items")
        val digest = MessageDigest.getInstance("SHA-256")
        return buildSet {
            for (index in 0 until items.length()) {
                val item = items.getJSONObject(index)
                val status = item.getString("status")
                if (status in attentionStatuses) {
                    val entry = JSONArray().put(item.getString("id")).put(status).toString()
                    add(digest.digest(entry.toByteArray()).joinToString("") { "%02x".format(it) })
                }
            }
        }
    }

    private fun JSONObject.deadline(): Long? = if (isNull("next_at")) null else getLong("next_at")

    private fun JSONObject.sentMessages(): List<ScheduledMailSent> {
        val sent = optJSONArray("sent") ?: return emptyList()
        return List(sent.length()) { index ->
            val item = sent.getJSONObject(index)
            ScheduledMailSent(item.optString("id"), item.optString("to"), item.optString("subject"))
        }
    }
}
