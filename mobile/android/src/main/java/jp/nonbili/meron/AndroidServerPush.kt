package jp.nonbili.meron

import android.app.Activity
import android.content.Context
import android.util.Log
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.RemoteMeronCore
import jp.nonbili.meron.shared.ServerApi
import jp.nonbili.meron.shared.ServerException
import jp.nonbili.meron.shared.ServerSignedOutException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage
import java.util.concurrent.TimeUnit

private const val TAG = "MeronServerPush"

/**
 * New mail from the servers the device signed in to, pushed through
 * UnifiedPush: the server keeps the user's mailboxes watched and sends each
 * arrival, encrypted to this device, to the push service the user's
 * distributor (ntfy, say) runs. Nothing on the phone stays awake for it.
 *
 * Each server profile is its own UnifiedPush instance, named by its id.
 */
object ServerPush {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** Registers every signed-in server that pushes, once a distributor is
     *  chosen: the one already in use, or the only one installed. With none
     *  installed, nothing is pushed. */
    fun sync(activity: Activity) {
        val context = activity.applicationContext
        val servers = ServerProfiles.allSignedIn(context)
        val allowed = AndroidNotificationService.canNotifyNewMail(context)
        syncedAllowed = allowed
        if (servers.isEmpty()) return
        if (!allowed) {
            // Pushes nobody could see: the server is told to stop, and
            // with that to keep no mailbox password for them.
            for ((profile, _) in servers) withdraw(context, profile.id)
            return
        }
        UnifiedPush.tryUseCurrentOrDefaultDistributor(activity) { ok ->
            if (ok) {
                registerAll(context)
            } else {
                Log.i(TAG, "no UnifiedPush distributor")
            }
        }
    }

    private fun registerAll(context: Context) {
        scope.launch {
            for ((profile, _) in ServerProfiles.allSignedIn(context)) {
                val info = runCatching { ServerApi(profile.url, HttpServerTransport()).info() }.getOrNull() ?: continue
                val key = info.push?.vapidKey.orEmpty()
                if (key.isBlank()) {
                    // The server pushes no longer, or never did.
                    UnifiedPush.unregister(context, profile.id)
                    continue
                }
                val label = profile.name.ifBlank { profile.serverName }.ifBlank { profile.url }
                runCatching { UnifiedPush.register(context, profile.id, "Meron: $label", key) }
                    .onFailure { Log.w(TAG, "register failed: ${it.javaClass.simpleName}") }
            }
        }
    }

    /** Whether notifications were allowed at the last [sync]. */
    @Volatile
    private var syncedAllowed: Boolean? = null

    /** [sync]s again when notifications were allowed or refused since. */
    fun syncIfPermissionChanged(activity: Activity) {
        if (syncedAllowed != null && syncedAllowed != AndroidNotificationService.canNotifyNewMail(activity)) sync(activity)
    }

    /** Stops pushes to [id], a profile signed out or forgotten. The server
     *  drops its registration with the device's token. */
    fun forget(
        context: Context,
        id: String,
    ) {
        selfUnregistered.add(id)
        runCatching { UnifiedPush.unregister(context.applicationContext, id) }
    }

    /** The instances the app unregistered itself, whose onUnregistered
     *  withdraws nothing: a registration may already be replacing it. */
    private val selfUnregistered: MutableSet<String> =
        java.util.concurrent.ConcurrentHashMap
            .newKeySet()

    internal fun unregisteredByApp(id: String): Boolean = selfUnregistered.remove(id)

    /** Stops pushes to [id], still signed in, and has its server drop the
     *  device's registration. */
    internal fun withdraw(
        context: Context,
        id: String,
        unregister: Boolean = true,
    ) {
        if (unregister) forget(context, id)
        enqueue(context, id, endpoint = "", p256dh = "", auth = "")
    }

    /** Tells [profileId]'s server where to push: as work that outlives
     *  the process and waits for a network, tried again while the server
     *  can't be reached. A newer endpoint replaces one not yet told. */
    internal fun registerEndpoint(
        context: Context,
        profileId: String,
        endpoint: PushEndpoint,
    ) {
        val keys = endpoint.pubKeySet
        if (keys == null) {
            Log.w(TAG, "endpoint without keys, not registered")
            return
        }
        enqueue(context, profileId, endpoint.url, keys.pubKey, keys.auth)
    }

    /** Registers the endpoint, or with none withdraws the device's. */
    private fun enqueue(
        context: Context,
        profileId: String,
        endpoint: String,
        p256dh: String,
        auth: String,
    ) {
        val request =
            OneTimeWorkRequestBuilder<PushRegisterWorker>()
                .setInputData(
                    workDataOf(
                        PushRegisterWorker.KEY_PROFILE_ID to profileId,
                        PushRegisterWorker.KEY_IDENTITY to ServerProfiles.identity(context, profileId).orEmpty(),
                        PushRegisterWorker.KEY_ENDPOINT to endpoint,
                        PushRegisterWorker.KEY_P256DH to p256dh,
                        PushRegisterWorker.KEY_AUTH to auth,
                    ),
                ).setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
        WorkManager
            .getInstance(context)
            .enqueueUniqueWork("meron-push-register:$profileId", ExistingWorkPolicy.REPLACE, request)
    }
}

/** Sends a push endpoint to its server, see [ServerPush.registerEndpoint]. */
class PushRegisterWorker(
    appContext: Context,
    workerParams: WorkerParameters,
) : CoroutineWorker(appContext, workerParams) {
    override suspend fun doWork(): Result {
        val profileId = inputData.getString(KEY_PROFILE_ID) ?: return Result.success()
        // Signed in again since as someone else, or elsewhere: the endpoint
        // was the previous one's, and ServerCalls tells nobody.
        val identity = inputData.getString(KEY_IDENTITY) ?: return Result.success()
        // Notifications refused since: the server is told to stop instead.
        val endpoint =
            inputData
                .getString(KEY_ENDPOINT)
                .orEmpty()
                .takeIf { AndroidNotificationService.canNotifyNewMail(applicationContext) }
                .orEmpty()
        val method = if (endpoint.isEmpty()) "push.unregister" else "push.register"
        val params =
            if (endpoint.isEmpty()) {
                JSONObject()
            } else {
                JSONObject()
                    .put("endpoint", endpoint)
                    .put("p256dh", inputData.getString(KEY_P256DH).orEmpty())
                    .put("auth", inputData.getString(KEY_AUTH).orEmpty())
            }
        // Signed out, or forgotten: nothing to tell.
        val response = ServerCalls.invoke(applicationContext, profileId, identity, method, params) ?: return Result.success()
        val error = response.optJSONObject("error") ?: return Result.success()
        if (error.optBoolean("transient")) return Result.retry()
        Log.w(TAG, "$method refused: ${redactMessage(error.optString("message"))}")
        return Result.success()
    }

    companion object {
        const val KEY_PROFILE_ID = "profileId"
        const val KEY_IDENTITY = "identity"
        const val KEY_ENDPOINT = "endpoint"
        const val KEY_P256DH = "p256dh"
        const val KEY_AUTH = "auth"
    }
}

/** Receives what servers push, through the user's UnifiedPush distributor. */
class MeronPushService : PushService() {
    override fun onNewEndpoint(
        endpoint: PushEndpoint,
        instance: String,
    ) {
        if (ServerProfiles.signedIn(this, instance) == null) {
            ServerPush.forget(this, instance)
            return
        }
        // Refused since the registration began: nothing could be shown.
        if (!AndroidNotificationService.canNotifyNewMail(this)) {
            ServerPush.withdraw(this, instance)
            return
        }
        ServerPush.registerEndpoint(this, instance, endpoint)
    }

    override fun onMessage(
        message: PushMessage,
        instance: String,
    ) {
        // Encrypted to this device's keys: a message that wasn't came from
        // someone other than the server.
        if (!message.decrypted) return
        if (ServerProfiles.signedIn(this, instance) == null) return
        val push = runCatching { JSONObject(message.content.toString(Charsets.UTF_8)) }.getOrNull() ?: return
        if (push.optInt("v") != 1) return
        when (push.optString("event")) {
            "mail.newMessages" -> {
                val detail = push.optJSONObject("detail") ?: return
                AndroidNotificationService.notifyNewMail(this, fillShortenedPush(detail), instance)
            }
        }
    }

    override fun onRegistrationFailed(
        reason: FailedReason,
        instance: String,
    ) {
        Log.w(TAG, "registration failed: $reason")
    }

    override fun onUnregistered(instance: String) {
        Log.i(TAG, "unregistered")
        // The distributor's doing, not the app's: the server is told, or it
        // would keep pushing, and keeping the mailbox password, for nothing.
        if (ServerPush.unregisteredByApp(instance)) return
        if (ServerProfiles.signedIn(this, instance) != null) ServerPush.withdraw(this, instance, unregister = false)
    }
}

/** A push cut to fit keeps the newest arrival's sender, subject and code at
 *  the top of [detail] only, its entry in `messages` holding the uid and
 *  thread alone: they go back into that entry, which the notification is
 *  built from. */
internal fun fillShortenedPush(detail: JSONObject): JSONObject {
    val newest = detail.optJSONArray("messages")?.optJSONObject(0) ?: return detail
    for (field in listOf("from", "subject", "preview", "code", "threadKey")) {
        if (newest.optString(field).isEmpty() && detail.optString(field).isNotEmpty() && !detail.isNull(field)) {
            newest.put(field, detail.getString(field))
        }
    }
    return detail
}

/** Events this process raises for a server profile's open app, as
 *  [MeronCoreNative.dispatchLocalEvent] does for the local one: a
 *  notification's action changed its mailbox, which the server's own events
 *  don't say. */
object ServerLocalEvents {
    private val listeners = java.util.concurrent.CopyOnWriteArrayList<Pair<String, (CoreEvent) -> Unit>>()

    fun dispatch(
        profileId: String,
        event: CoreEvent,
    ) {
        listeners.filter { it.first == profileId }.forEach { it.second(event) }
    }

    fun subscribe(
        profileId: String,
        listener: (CoreEvent) -> Unit,
    ): CloseableHandle {
        val entry = profileId to listener
        listeners.add(entry)
        return CloseableHandle { listeners.remove(entry) }
    }
}

/** A server profile's core, its events joined by [ServerLocalEvents]'. */
internal class ServerProfileCore(
    private val core: MeronCore,
    private val profileId: String,
) : MeronCore by core {
    override fun events(): CoreEventStream =
        object : CoreEventStream {
            override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle {
                val remote = core.events().subscribe(listener)
                val local = ServerLocalEvents.subscribe(profileId, listener)
                return CloseableHandle {
                    remote.close()
                    local.close()
                }
            }
        }
}

/** Commands a background task runs on a server profile's server. */
object ServerCalls {
    /** Runs [request] (`{"id":..,"method":..,"params":..}`, as the local core
     *  takes it) on [profileId]'s server, and answers as the local core does,
     *  an error as `{"error":{"message":..}}`, marked `transient` when
     *  worth trying again. Null when the profile is
     *  signed out, or gone. */
    suspend fun invoke(
        context: Context,
        profileId: String,
        identity: String,
        request: String,
    ): JSONObject? {
        val fields = JSONObject(request)
        return invoke(context, profileId, identity, fields.getString("method"), fields.optJSONObject("params") ?: JSONObject())
    }

    /** [identity] is who the caller meant to reach: a profile signed in
     *  again as someone else, or elsewhere, gets nothing. */
    suspend fun invoke(
        context: Context,
        profileId: String,
        identity: String,
        method: String,
        params: JSONObject,
    ): JSONObject? {
        val (profile, token) = ServerProfiles.signedIn(context, profileId, identity) ?: return null
        val core =
            RemoteMeronCore(profile.url, token, HttpServerTransport()) {
                // Not when signed in again since: the new token keeps pushes.
                if (ServerProfiles.signedOut(context, profileId, token)) {
                    ServerPush.forget(context, profileId)
                    AndroidNotificationService.cancelProfile(context, profileId)
                }
            }
        return try {
            JSONObject(core.invoke(method, params.toString()))
        } catch (_: ServerSignedOutException) {
            null
        } catch (e: ServerException) {
            // A server down for a moment (or the proxy before it), or busy
            // with the user's other requests, is worth trying again; one that
            // refused the command isn't.
            JSONObject().put("error", JSONObject().put("message", e.message.orEmpty()).put("transient", e.status >= 500 || e.status == 429))
        } catch (e: Exception) {
            // Unreachable, as the local core's network failures, tried again.
            JSONObject().put("error", JSONObject().put("message", "unreachable: ${e.javaClass.simpleName}").put("transient", true))
        }
    }
}
