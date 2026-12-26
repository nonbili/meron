package jp.nonbili.meron

import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import jp.nonbili.meron.shared.parseNotificationThreadId
import jp.nonbili.meron.ui.LOCAL_PROFILE_ID
import org.json.JSONObject
import java.util.concurrent.Executors

/** One local alarm for the next reminder; independent of mail push and network.
 * Re-read the plan at delivery, so completed/deleted/rescheduled tasks cannot
 * produce stale notifications. Alarms are inexact and may be delayed by Android.
 */
object AndroidReminders {
    private const val CHANNEL = "meron_reminders"
    private val executor = Executors.newSingleThreadExecutor()

    fun refresh(context: Context) {
        val app = context.applicationContext
        executor.execute {
            runCatching { reconcile(app) }.onFailure {
                Log.w("MeronReminders", "Unable to refresh reminders", it)
                schedule(app, System.currentTimeMillis() / 1000 + 900)
            }
        }
    }

    fun receive(
        context: Context,
        finish: () -> Unit,
    ) {
        executor.execute {
            try {
                reconcile(context.applicationContext)
            } catch (error: Exception) {
                Log.w("MeronReminders", "Unable to deliver reminders", error)
                schedule(context, System.currentTimeMillis() / 1000 + 900)
            } finally {
                finish()
            }
        }
    }

    private fun invoke(
        method: String,
        params: JSONObject = JSONObject(),
    ): JSONObject {
        val request = JSONObject().put("id", 94).put("method", method).put("params", params)
        val response = JSONObject(MeronCoreNative.invokeJson(request.toString()))
        check(!response.has("error")) { "Reminder request failed" }
        return response.getJSONObject("result")
    }

    /** Whether reminders can be shown: notifications allowed, and their
     *  channel, made here, not muted. */
    fun canShow(context: Context): Boolean {
        val nativeManager = context.getSystemService(NotificationManager::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val local = localizedAppContext(context)
            nativeManager.createNotificationChannel(NotificationChannel(CHANNEL, local.getString(R.string.reminders_title), NotificationManager.IMPORTANCE_DEFAULT))
        }
        val channelEnabled =
            Build.VERSION.SDK_INT < Build.VERSION_CODES.O ||
                nativeManager.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
        return AndroidNotificationService.canNotify(context) &&
            NotificationManagerCompat.from(context).areNotificationsEnabled() &&
            channelEnabled
    }

    /** Shows one of [profileId]'s server's, pushed or heard by its open app,
     *  which may both bring it: once. */
    fun showFromServer(
        context: Context,
        reminder: JSONObject,
        profileId: String,
    ) {
        val key = reminder.optString("key")
        if (key.isEmpty() || !canShow(context)) return
        val identity = ServerProfiles.identity(context, profileId) ?: return
        synchronized(shownFromServer) {
            if (shownFromServer.put("$identity#$key", Unit) != null) return
        }
        show(context, reminder, "$profileId#$key", serverGroup(profileId), profileId)
    }

    /** Withdraws those of [profileId]'s server, signed out of or forgotten. */
    fun cancelFromServer(
        context: Context,
        profileId: String,
    ) {
        try {
            context
                .getSystemService(NotificationManager::class.java)
                .activeNotifications
                .filter { it.notification.group == serverGroup(profileId) }
                .forEach { NotificationManagerCompat.from(context).cancel(it.tag, it.id) }
        } catch (_: RuntimeException) {
            // Reading the shade back can be refused; the rows then stay.
        }
    }

    private fun serverGroup(profileId: String) = "meron_reminders:$profileId"

    /** The last shown from servers, by whose they are and their key. */
    private val shownFromServer =
        object : LinkedHashMap<String, Unit>() {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Unit>?): Boolean = size > 200
        }

    /** Posts [reminder] under [tag]; whether it could be. */
    private fun show(
        context: Context,
        reminder: JSONObject,
        tag: String,
        group: String? = null,
        profileId: String = LOCAL_PROFILE_ID,
    ): Boolean {
        val local = localizedAppContext(context)
        // A task made from mail opens it; anything else only opens the app.
        val mail = parseNotificationThreadId(reminder.optString("thread_id"))
        val open = mail?.let { AndroidNotificationService.openAppIntent(context, it.accountId, it.folder, it.threadKey, profileId) } ?: PendingIntent.getActivity(context, 0, Intent(context, ComposeMainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        val kind = local.getString(if (reminder.getString("kind") == "tasks") R.string.tasks_title else R.string.calendar_title)
        val body = listOf(kind, reminder.optString("body")).filter { it.isNotBlank() }.joinToString(" · ")
        val notification =
            NotificationCompat
                .Builder(local, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat_mail)
                .setContentTitle(reminder.getString("title"))
                .setContentText(body)
                .setContentIntent(open)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setAutoCancel(true)
                .setGroup(group)
                .build()
        return try {
            // A tag preserves the full key and cannot collide with mail ids.
            NotificationManagerCompat.from(context).notify(tag, 0, notification)
            true
        } catch (_: SecurityException) {
            // Permission may be revoked between checking and posting.
            false
        }
    }

    private fun reconcile(context: Context) {
        if (!MeronCoreNative.isLoaded()) return
        val init = JSONObject(MeronCoreNative.initJson(context.filesDir.absolutePath, MeronDbKey.get(context)))
        check(!init.has("error")) { "Reminder store unavailable" }
        val enabled = canShow(context)
        val prefs = context.getSharedPreferences("meron_reminders", Context.MODE_PRIVATE)
        if (enabled && !prefs.getBoolean("enabled", false)) {
            // Enabling notifications starts with upcoming reminders, without
            // replaying every item that fell due while notifications were off.
            invoke("reminders.skipPast")
        }
        prefs.edit().putBoolean("enabled", enabled).apply()
        val plan = invoke("reminders.list").getJSONArray("reminders")
        val now = System.currentTimeMillis() / 1000
        var delivered = 0
        if (enabled) {
            for (i in 0 until plan.length()) {
                val reminder = plan.getJSONObject(i)
                if (reminder.getLong("at") > now) break
                val claimed = invoke("reminders.claim", JSONObject().put("key", reminder.getString("key"))).optJSONObject("reminder") ?: continue
                if (show(context, claimed, claimed.getString("key"))) delivered += 1
            }
        }
        // Renew the rolling recurrence plan daily even when nothing is due.
        var next = now + if (delivered >= 64) 60 else 86_400
        for (i in 0 until plan.length()) {
            val at = plan.getJSONObject(i).getLong("at")
            if (at > now) next = minOf(next, at)
        }
        schedule(context, next)
    }

    private fun schedule(
        context: Context,
        next: Long,
    ) {
        val alarm = context.getSystemService(AlarmManager::class.java)
        val intent = PendingIntent.getBroadcast(context, 0, Intent(context, AndroidReminderReceiver::class.java), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        alarm.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, next * 1000, intent)
    }
}

class AndroidReminderReceiver : BroadcastReceiver() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        if (intent.action == Intent.ACTION_TIMEZONE_CHANGED) ServerPush.timeZoneChanged(context)
        // Nothing else starts live push before the app is next opened. Both
        // broadcasts may start a foreground service of its type (specialUse).
        if (intent.action == Intent.ACTION_BOOT_COMPLETED || intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
            AndroidMailPushService.start(context)
        }
        val pending = goAsync()
        AndroidReminders.receive(context) { pending.finish() }
    }
}
