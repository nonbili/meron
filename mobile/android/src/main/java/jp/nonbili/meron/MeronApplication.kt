package jp.nonbili.meron

import android.app.Application

/**
 * Process-wide setup that must be in place before any component runs — the
 * activity, the push service, and the background sync worker all start from
 * here, and a crash in any of them should reach the diagnostic log.
 */
class MeronApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        // Native DNS discovery needs the application Context before any core
        // command can reach Hickory's Android system resolver.
        MeronCoreNative.initializeAndroidContext(this)
        MeronCoreNative.addCoreEventListener { json ->
            val event = org.json.JSONObject(json)
            val name = event.optString("event")
            if (name == "scheduled.changed" && event.optJSONObject("detail")?.optBoolean("replan") == true) {
                AndroidScheduledMail.refresh(this)
            }
            if (name in listOf("ready", "calendar.changed", "tasks.changed", "mail.synced")) {
                AndroidReminders.refresh(this)
            }
            // An IDLE watch syncs without going through a command, and may have
            // brought in mail read or removed on another device.
            if (name == "mail.synced" || name == "mail.newMessages") {
                AndroidNotificationService.requestReconcile(this)
            }
            if (name.startsWith("chat.")) {
                event.optJSONObject("detail")?.let { AndroidChatNotifications.onCoreEvent(this, name, it) }
            }
        }
        AndroidReminders.refresh(this)
        AndroidCrashLog.install(this)
        AndroidSyncDiagnosticLog.installUiLogSink(this)
        AndroidProcessExitLog.install(this)
    }
}
