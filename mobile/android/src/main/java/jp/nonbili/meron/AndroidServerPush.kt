package jp.nonbili.meron

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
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
import jp.nonbili.meron.shared.ServerInfo
import jp.nonbili.meron.shared.ServerSignedOutException
import jp.nonbili.meron.ui.ServerPushStatus
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage
import java.util.TimeZone
import java.util.concurrent.TimeUnit

private const val TAG = "MeronServerPush"
private const val PREFS = "meron_server_push"

/** The servers that said they don't push. */
private const val KEY_SILENT = "silent"

/** The instances registered with the push app: an endpoint came. */
private const val KEY_ENDPOINTS = "endpoints"

/** The servers that took this device's endpoint. */
private const val KEY_ACCEPTED = "accepted"

/** Whether the user chose the app's own FCM distributor in the picker. */
private const val KEY_OWN_CHOSEN = "ownChosen"

/** Before an instance's id: the endpoint it was given last. */
private const val KEY_ENDPOINT_PREFIX = "endpoint:"

/** A task or an event of a server's to remind the user of. */
private const val REMINDER_EVENT = "reminder.due"

/** Google Play services, through which the app's own FCM distributor
 *  pushes. */
private const val PLAY_SERVICES = "com.google.android.gms"

/** Where to find a push app, a UnifiedPush distributor. */
private const val DISTRIBUTORS_URL = "https://unifiedpush.org/users/distributors/"

/**
 * New mail from the servers the device signed in to, pushed through
 * UnifiedPush: the server keeps the user's mailboxes watched and sends each
 * arrival, encrypted to this device, to the push service the user's
 * distributor (ntfy, say) runs. Nothing on the phone stays awake for it.
 *
 * Each server profile is its own UnifiedPush instance, named by its id.
 */
object ServerPush {
    /** Asks every signed-in server whether it pushes, and registers with
     *  those that do once a distributor is chosen: the one already in use,
     *  or the only one installed. With none installed, nothing is pushed. */
    fun sync(activity: Activity) {
        val context = activity.applicationContext
        val servers = ServerProfiles.allSignedIn(context)
        val shown = shown(context)
        val allowed = shown.any
        val wasAllowed = synced?.any
        synced = shown
        if (servers.isEmpty()) return
        if (!allowed) {
            // Pushes nobody could see: the server is told to stop, and
            // with that to keep no mailbox password for them. Once a run
            // of the app is enough.
            if (wasAllowed != false) for ((profile, _) in servers) withdraw(context, profile.id)
            // Still asked whether they push, for the settings to say
            // whether turning notifications on would bring any.
            registerAll(context)
            return
        }
        val installed = distributors(context)
        if (installed.isEmpty()) {
            // No push app that could register (Play services disabled
            // counts): asked still, for the settings to say one would help.
            registerAll(context)
            return
        }
        val chosen = chosenDistributor(context, installed)
        if (chosen != null) {
            if (chosen != UnifiedPush.getSavedDistributor(context)) {
                UnifiedPush.saveDistributor(context, chosen)
                // The servers have yet to take the new endpoints. (The
                // connector drops the old registrations before unregistering
                // them from the one given up: no onUnregistered comes.)
                clear(context, KEY_ACCEPTED)
            }
            registerAll(context)
            return
        }
        // Several push apps: the one the user made the system's default, if
        // any; else the settings ask which (the app's own, picked by none,
        // pushing meanwhile).
        val before = UnifiedPush.getSavedDistributor(context)
        UnifiedPush.tryUseDefaultDistributor(activity) { ok ->
            if (!ok) Log.i(TAG, "no UnifiedPush distributor chosen")
            if (ok && UnifiedPush.getSavedDistributor(context) != before) {
                // The servers have yet to take the new endpoints.
                clear(context, KEY_ACCEPTED)
            }
            // Asked even with none, for the settings to tell whether one
            // would help.
            registerAll(context)
        }
    }

    /** The push app to use among those [installed]: the app's own FCM
     *  distributor (Play builds, with Play services) if the user picked it;
     *  else the push app of their own in use; else their only one; else,
     *  with none, the app's own. Null with none at all, or several of their
     *  own and none in use: the system's default, if any, is used then. */
    private fun chosenDistributor(
        context: Context,
        installed: List<String>,
    ): String? {
        val own = context.packageName
        val ownChosen = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_OWN_CHOSEN, false)
        if (ownChosen && own in installed) return own
        val others = installed - own
        val current = UnifiedPush.getAckDistributor(context) ?: UnifiedPush.getSavedDistributor(context)
        if (current != null && current in others) return current
        return others.singleOrNull() ?: own.takeIf { others.isEmpty() && it in installed }
    }

    /** Asks each signed-in server whether it pushes, and registers with
     *  it: as work that waits for a network, tried again for a while when
     *  the server can't be reached now. */
    private fun registerAll(context: Context) {
        for ((profile, _) in ServerProfiles.allSignedIn(context)) {
            val request =
                OneTimeWorkRequestBuilder<PushDiscoverWorker>()
                    .setInputData(
                        workDataOf(
                            PushRegisterWorker.KEY_PROFILE_ID to profile.id,
                            PushRegisterWorker.KEY_IDENTITY to ServerProfiles.identity(context, profile.id).orEmpty(),
                        ),
                    ).setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                    .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                    .build()
            WorkManager
                .getInstance(context)
                .enqueueUniqueWork("meron-push-discover:${profile.id}", ExistingWorkPolicy.REPLACE, request)
        }
    }

    /** Notes whether the server [id] pushes, as it last said: one that
     *  doesn't asks for no push app. */
    internal fun setPushes(
        context: Context,
        id: String,
        pushes: Boolean,
    ) {
        mark(context, KEY_SILENT, id, !pushes)
    }

    /** Puts [id] in the set [key] or takes it out; whether it was in. */
    @Synchronized
    private fun mark(
        context: Context,
        key: String,
        id: String,
        on: Boolean,
    ): Boolean {
        val prefs = seeded(context)
        val ids = prefs.getStringSet(key, emptySet()).orEmpty()
        val next = if (on) ids + id else ids - id
        if (next != ids) {
            prefs.edit().putStringSet(key, next).apply()
            changed()
        }
        return id in ids
    }

    @Synchronized
    private fun marked(
        context: Context,
        key: String,
    ): Set<String> = seeded(context).getStringSet(key, emptySet()).orEmpty()

    @Synchronized
    private fun clear(
        context: Context,
        key: String,
    ) {
        seeded(context).edit().putStringSet(key, emptySet()).apply()
        changed()
    }

    /** The preferences, with the endpoints of a version that kept no note
     *  of them taken to be every signed-in server's, as it registered all. */
    private fun seeded(context: Context): SharedPreferences {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (!prefs.contains(KEY_ENDPOINTS)) {
            val ids = ServerProfiles.allSignedIn(context).map { it.first.id }.toSet()
            prefs.edit().putStringSet(KEY_ENDPOINTS, ids).apply()
        }
        return prefs
    }

    /** Notes that [id] is registered with the push app, or about to be. */
    internal fun registering(
        context: Context,
        id: String,
    ) {
        mark(context, KEY_ENDPOINTS, id, true)
    }

    /** Notes the endpoint the push app gave [id]: one other than the last
     *  is yet to be taken by its server. */
    @Synchronized
    internal fun endpointCame(
        context: Context,
        id: String,
        url: String,
    ) {
        registering(context, id)
        val prefs = seeded(context)
        if (prefs.getString(KEY_ENDPOINT_PREFIX + id, null) == url) return
        prefs.edit().putString(KEY_ENDPOINT_PREFIX + id, url).apply()
        mark(context, KEY_ACCEPTED, id, false)
    }

    /** Notes whether [id]'s server holds this device's endpoint. */
    internal fun setAccepted(
        context: Context,
        id: String,
        accepted: Boolean,
    ) {
        mark(context, KEY_ACCEPTED, id, accepted)
    }

    /** Notes that the push app dropped [id]'s registration itself. */
    internal fun droppedByPushApp(
        context: Context,
        id: String,
    ) {
        mark(context, KEY_ENDPOINTS, id, false)
        mark(context, KEY_ACCEPTED, id, false)
        forgetEndpoint(context, id)
    }

    @Synchronized
    private fun forgetEndpoint(
        context: Context,
        id: String,
    ) {
        seeded(context).edit().remove(KEY_ENDPOINT_PREFIX + id).apply()
    }

    /** Counts what changes [status] outside the app's sight: a server's
     *  answer, a registration. Compose state, for the settings to read. */
    var revision by mutableIntStateOf(0)
        private set

    internal fun changed() {
        Snapshot.withMutableSnapshot { revision++ }
    }

    /** Where pushes stand for the signed-in servers that push, or are yet
     *  to say; null with none. */
    fun status(context: Context): ServerPushStatus? {
        val silent = marked(context, KEY_SILENT)
        val pushing = ServerProfiles.allSignedIn(context).map { it.first.id }.filter { it !in silent }
        if (pushing.isEmpty()) return null
        if (!AndroidNotificationService.canNotifyNewMail(context)) return ServerPushStatus.NotificationsOff
        val installed = distributors(context)
        if (installed.isEmpty()) return ServerPushStatus.NoPushApp
        val app = chosenDistributor(context, installed) ?: return ServerPushStatus.ChoosePushApp
        val label = distributorLabel(context, app)
        // Pushed only once every server took this device's endpoint.
        val accepted = marked(context, KEY_ACCEPTED)
        return if (pushing.all { it in accepted }) ServerPushStatus.On(label) else ServerPushStatus.Connecting(label)
    }

    /** Does what [status] asks: lets the user choose among the push apps
     *  installed, sends them to install one, or to turn notifications on. */
    fun fix(
        activity: Activity,
        onChanged: () -> Unit,
    ) {
        when (status(activity)) {
            null -> {
                onChanged()
            }

            ServerPushStatus.NotificationsOff -> {
                openSettings(
                    activity,
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                            .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                    } else {
                        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null))
                    },
                )
            }

            ServerPushStatus.NoPushApp -> {
                openSettings(activity, Intent(Intent.ACTION_VIEW, Uri.parse(DISTRIBUTORS_URL)))
            }

            ServerPushStatus.ChoosePushApp, is ServerPushStatus.On, is ServerPushStatus.Connecting -> {
                val installed = distributors(activity)
                if (installed.size < 2) {
                    // Only one to use: asked again, which shows how it went.
                    sync(activity)
                    onChanged()
                    return
                }
                // Listed here, not by UnifiedPush's picker, which leaves out
                // the app's own (it has no link activity).
                val labels = installed.map { distributorLabel(activity, it) }.toTypedArray()
                val current = chosenDistributor(activity, installed)
                AlertDialog
                    .Builder(activity)
                    .setTitle(localizedAppContext(activity).getString(R.string.profiles_push))
                    .setSingleChoiceItems(labels, installed.indexOf(current)) { dialog, which ->
                        dialog.dismiss()
                        use(activity, installed[which])
                        onChanged()
                    }.setOnCancelListener { onChanged() }
                    .show()
            }
        }
    }

    /** Pushes through [distributor], the user's pick, from now on. */
    private fun use(
        activity: Activity,
        distributor: String,
    ) {
        val before = UnifiedPush.getSavedDistributor(activity)
        // Chosen over a push app of the user's own: kept.
        activity
            .getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(KEY_OWN_CHOSEN, distributor == activity.packageName)
            .apply()
        if (distributor != UnifiedPush.getSavedDistributor(activity)) UnifiedPush.saveDistributor(activity, distributor)
        if (before != distributor) {
            // The servers have yet to take the new endpoints.
            clear(activity, KEY_ACCEPTED)
        }
        // Registered again, through the one picked.
        registerAll(activity.applicationContext)
    }

    /** The push apps installed, the app's own FCM distributor among them
     *  only while Play services is enabled: installed but disabled, it can't
     *  register. */
    internal fun distributors(context: Context): List<String> {
        val all = UnifiedPush.getDistributors(context)
        if (context.packageName !in all) return all
        val enabled =
            runCatching { context.packageManager.getApplicationInfo(PLAY_SERVICES, 0).enabled }.getOrDefault(false)
        return if (enabled) all else all - context.packageName
    }

    /** What the user knows [distributor] as: the app's own goes through
     *  Play services. */
    private fun distributorLabel(
        context: Context,
        distributor: String,
    ): String {
        val named = if (distributor == context.packageName) PLAY_SERVICES else distributor
        return runCatching {
            context.packageManager.run { getApplicationLabel(getApplicationInfo(named, 0)).toString() }
        }.getOrDefault(named)
    }

    private fun openSettings(
        activity: Activity,
        intent: Intent,
    ) {
        runCatching { activity.startActivity(intent) }
            .onFailure { Log.w(TAG, "nowhere to go: ${it.javaClass.simpleName}") }
    }

    /** Which of what servers push can be shown: each has a channel of its
     *  own to mute. */
    private data class Shown(
        val mail: Boolean,
        val reminders: Boolean,
        val chats: Boolean,
    ) {
        val any get() = mail || reminders || chats
    }

    private fun shown(context: Context) =
        Shown(
            mail = AndroidNotificationService.canNotifyNewMail(context),
            reminders = AndroidReminders.canShow(context),
            chats = AndroidChatNotifications.canShow(context),
        )

    /** Whether anything a server pushes can be shown. */
    internal fun canShow(context: Context): Boolean = shown(context).any

    /** What could be shown at the last [sync]. */
    @Volatile
    private var synced: Shown? = null

    /** Tells each signed-in server the time zone the phone is in now. */
    fun timeZoneChanged(context: Context) = registerAll(context.applicationContext)

    /** [sync]s again when notifications were allowed or refused since. */
    fun syncIfPermissionChanged(activity: Activity) {
        if (synced != null && synced != shown(activity)) sync(activity)
    }

    /** Stops pushes to [id], a profile signed out or forgotten. The server
     *  drops its registration with the device's token. */
    fun forget(
        context: Context,
        id: String,
    ) {
        mark(context, KEY_ACCEPTED, id, false)
        forgetEndpoint(context, id)
        // Never registered: unregistering it would have the connector
        // forget the push app chosen, with no registration left.
        if (!mark(context, KEY_ENDPOINTS, id, false)) return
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
                .takeIf { ServerPush.canShow(applicationContext) }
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
                    .put("reminders", AndroidReminders.canShow(applicationContext))
                    .put("chats", AndroidChatNotifications.canShow(applicationContext))
            }
        // Signed out, or forgotten: nothing to tell.
        val response = ServerCalls.invoke(applicationContext, profileId, identity, method, params) ?: return Result.success()
        val error = response.optJSONObject("error")
        if (error?.optBoolean("transient") == true) return Result.retry()
        ServerPush.setAccepted(applicationContext, profileId, error == null && endpoint.isNotEmpty())
        if (error != null) Log.w(TAG, "$method refused: ${redactMessage(error.optString("message"))}")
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

/** Asks a server whether it pushes, and registers this device's
 *  distributor with it, or unregisters when it no longer does: see
 *  [ServerPush.sync]. */
class PushDiscoverWorker(
    appContext: Context,
    workerParams: WorkerParameters,
) : CoroutineWorker(appContext, workerParams) {
    override suspend fun doWork(): Result {
        val profileId = inputData.getString(PushRegisterWorker.KEY_PROFILE_ID) ?: return Result.success()
        val identity = inputData.getString(PushRegisterWorker.KEY_IDENTITY) ?: return Result.success()
        // Signed out, or in again elsewhere, since: a newer sync has it.
        val (profile, _) = ServerProfiles.signedIn(applicationContext, profileId, identity) ?: return Result.success()
        val info =
            runCatching { ServerApi(profile.url, HttpServerTransport()).info() }.getOrElse {
                // Down, or the phone off its network: the app's next start
                // tries again, after a long enough while.
                Log.i(TAG, "push discovery failed: ${it.javaClass.simpleName}")
                return if (runAttemptCount < MAX_ATTEMPTS) Result.retry() else Result.success()
            }
        val zoneTold = tellTimeZone(info, profileId, identity)
        register(info, profile, profileId)
        return if (zoneTold || runAttemptCount >= MAX_ATTEMPTS) Result.success() else Result.retry()
    }

    /** Tells the server the phone's time zone, as its days are the user's: a
     *  task due on one is reminded of at nine here. False when it is worth
     *  trying again. */
    private suspend fun tellTimeZone(
        info: ServerInfo,
        profileId: String,
        identity: String,
    ): Boolean {
        if (SET_TIME_ZONE !in info.commands) return true
        val zone = JSONObject().put("time_zone", TimeZone.getDefault().id)
        val answer = ServerCalls.invoke(applicationContext, profileId, identity, SET_TIME_ZONE, zone)
        return answer?.optJSONObject("error")?.optBoolean("transient") != true
    }

    /** Registers this device with the server's pushes, if it has any and
     *  they could be shown. */
    private fun register(
        info: ServerInfo,
        profile: ServerProfile,
        profileId: String,
    ) {
        val key = info.push?.vapidKey.orEmpty()
        ServerPush.setPushes(applicationContext, profileId, key.isNotBlank())
        if (key.isBlank()) {
            // The server pushes no longer, or never did.
            ServerPush.forget(applicationContext, profileId)
            return
        }
        // Nothing could be shown: sync registers once notifications are on.
        if (!ServerPush.canShow(applicationContext)) return
        // No usable push app chosen: sync registers once there is one.
        val saved = UnifiedPush.getSavedDistributor(applicationContext)
        if (saved == null || saved !in ServerPush.distributors(applicationContext)) return
        // Pending, it is unregistered too when forgotten.
        ServerPush.registering(applicationContext, profileId)
        val label = profile.name.ifBlank { profile.serverName }.ifBlank { profile.url }
        runCatching { UnifiedPush.register(applicationContext, profileId, "Meron: $label", key) }
            .onFailure { Log.w(TAG, "register failed: ${it.javaClass.simpleName}") }
    }

    private companion object {
        /** About a day of exponential backoff from 30 s. */
        const val MAX_ATTEMPTS = 12

        const val SET_TIME_ZONE = "user.setTimeZone"
    }
}

/** Receives what servers push, through the user's UnifiedPush distributor. */
class MeronPushService : PushService() {
    override fun onNewEndpoint(
        endpoint: PushEndpoint,
        instance: String,
    ) {
        ServerPush.endpointCame(this, instance, endpoint.url)
        if (ServerProfiles.signedIn(this, instance) == null) {
            ServerPush.forget(this, instance)
            return
        }
        // Refused since the registration began: nothing could be shown.
        if (!ServerPush.canShow(this)) {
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

            "chat.arrived", "chat.settled" -> {
                AndroidChatNotifications.onPush(this, push.getString("event"), push.optJSONObject("detail") ?: return, instance)
            }

            REMINDER_EVENT -> {
                AndroidReminders.showFromServer(this, push.optJSONObject("detail") ?: return, instance)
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
        ServerPush.droppedByPushApp(this, instance)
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

/** A server profile's core, its events joined by [ServerLocalEvents]', and
 *  the reminders and chat messages among them shown. */
internal class ServerProfileCore(
    private val context: Context,
    private val core: MeronCore,
    private val profileId: String,
) : MeronCore by core {
    override fun events(): CoreEventStream =
        object : CoreEventStream {
            override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle {
                val remote =
                    core.events().subscribe { event ->
                        if (event.name == REMINDER_EVENT) {
                            AndroidReminders.showFromServer(context, JSONObject(event.detailJson), profileId)
                        }
                        if (event.name.startsWith("chat.") || event.name == "gateway.streamOpened") {
                            AndroidChatNotifications.onCoreEvent(context, event.name, JSONObject(event.detailJson), profileId)
                        }
                        listener(event)
                    }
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
