package jp.nonbili.meron

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import jp.nonbili.meron.shared.accountIdIsRss
import jp.nonbili.meron.shared.backgroundRefreshSummaryKey
import jp.nonbili.meron.ui.LOCAL_PROFILE_ID
import jp.nonbili.meron.ui.MailOnScreen
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/** One new mail, as the shade shows it. Built from a `mail.newMessages` entry. */
data class NewMailItem(
    val uid: Long,
    val from: String,
    val subject: String,
    val preview: String,
    val threadKey: String,
    val date: Long,
    /** A verification mail's one-time code, found by the core; empty for any
     *  other mail. Offered as a "copy code" button. */
    val code: String = "",
    /** A feed entry's stable key, empty for mail (which has a uid instead).
     *  A feed is one thread, so this is all that tells its entries apart. */
    val itemKey: String = "",
)

/** A batch of arrivals for one account: one notification per item, under a
 *  per-account group summary. */
data class NewMailBatch(
    val accountId: String,
    val accountName: String,
    val folder: String,
    val count: Int,
    val items: List<NewMailItem>,
    /** The profile the mail is in: the local one, or a server the device
     *  signed in to, whose push brought it. */
    val profileId: String = LOCAL_PROFILE_ID,
)

internal fun shouldNotifyScheduledMailAttention(
    fingerprints: Set<String>,
    notified: Set<String>,
    hasPermission: Boolean,
): Boolean = hasPermission && fingerprints.any { it !in notified }

object AndroidNotificationService {
    private const val CHANNEL_ID = "meron_sync"

    /** New mail lives on its own channel so muting background-refresh status
     *  notifications doesn't mute the mail itself (and vice versa). */
    private const val MAIL_CHANNEL_ID = "meron_new_mail"

    /** Private extra: the summary row a child stands for, see [activeLines]. */
    private const val EXTRA_SUMMARY_LINE = "jp.nonbili.meron.extra.SUMMARY_LINE"

    /** Private extra marking a row that sits in the mail group but is not mail
     *  — an undo offer, a failure report. [activeLines] skips these, or the
     *  summary would count them as arrivals and list them as messages. */
    private const val EXTRA_ANCILLARY = "jp.nonbili.meron.extra.ANCILLARY"

    /** Private extras on the group summary: what to rebuild it with after
     *  [reconcileNewMail] withdraws rows, which knows only the rows. */
    private const val EXTRA_SUMMARY_ACCOUNT_NAME = "jp.nonbili.meron.extra.SUMMARY_ACCOUNT_NAME"
    private const val EXTRA_SUMMARY_FOLDER = "jp.nonbili.meron.extra.SUMMARY_FOLDER"

    /** Private extras: the core store row a child stands for, see
     *  [newMailStoreKey]. Absent on rows posted before they existed. */
    private const val EXTRA_STORE_FOLDER = "jp.nonbili.meron.extra.STORE_FOLDER"
    private const val EXTRA_STORE_MESSAGE_ID = "jp.nonbili.meron.extra.STORE_MESSAGE_ID"

    /** Reconciles run one at a time, off the caller's thread, and a request
     *  made while one is queued joins it rather than adding another. */
    private val reconcileExecutor = Executors.newSingleThreadExecutor()
    private val reconcileQueued = AtomicBoolean(false)
    private const val NOTIFICATION_ID = 1001
    private const val SCHEDULED_MAIL_NOTIFICATION_ID = 1002
    private const val SCHEDULED_MAIL_SENT_NOTIFICATION_ID = 1003
    const val EXTRA_ACCOUNT_ID = "jp.nonbili.meron.extra.ACCOUNT_ID"
    const val EXTRA_FOLDER = "jp.nonbili.meron.extra.FOLDER"
    const val EXTRA_THREAD_KEY = "jp.nonbili.meron.extra.THREAD_KEY"

    /** Set when a row's Move button opened the app: the conversation opens with
     *  the folder picker over it. */
    const val EXTRA_MOVE = "jp.nonbili.meron.extra.MOVE"
    const val EXTRA_MOVE_ACCOUNT_NAME = "jp.nonbili.meron.extra.MOVE_ACCOUNT_NAME"

    /** The profile a notification's mail is in; absent for the local one. */
    const val EXTRA_PROFILE_ID = "jp.nonbili.meron.extra.PROFILE_ID"

    /** Who that profile reached when the notification was posted, see
     *  [ServerProfiles.identity]. */
    const val EXTRA_PROFILE_IDENTITY = "jp.nonbili.meron.extra.PROFILE_IDENTITY"

    fun refreshChannelIdForTesting(): String = CHANNEL_ID

    fun mailChannelIdForTesting(): String = MAIL_CHANNEL_ID

    fun ensureChannels(base: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val context = localizedAppContext(base)
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID,
                context.getString(R.string.mobile_android_sync_channel_name),
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                description = context.getString(R.string.mobile_android_sync_channel_desc)
            },
        )
        manager.createNotificationChannel(
            NotificationChannel(
                MAIL_CHANNEL_ID,
                context.getString(R.string.mobile_android_new_mail_channel_name),
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                description = context.getString(R.string.mobile_android_new_mail_channel_desc)
            },
        )
    }

    fun canNotify(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED

    /** Whether new mail can reach the shade at all: allowed, the app not
     *  blocked, and its new-mail channel not muted. */
    fun canNotifyNewMail(context: Context): Boolean {
        if (!canNotify(context) || !NotificationManagerCompat.from(context).areNotificationsEnabled()) return false
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return true
        val channel = context.getSystemService(NotificationManager::class.java).getNotificationChannel(MAIL_CHANNEL_ID)
        return channel == null || channel.importance != NotificationManager.IMPORTANCE_NONE
    }

    fun updateScheduledMailAttention(
        base: Context,
        fingerprints: Set<String>,
    ) {
        val context = localizedAppContext(base)
        val manager = NotificationManagerCompat.from(context)
        val prefs = context.getSharedPreferences("scheduled_mail", Context.MODE_PRIVATE)
        val key = "attention_fingerprints"
        if (fingerprints.isEmpty()) {
            manager.cancel(SCHEDULED_MAIL_NOTIFICATION_ID)
            prefs.edit().remove(key).apply()
            return
        }
        val notified = prefs.getStringSet(key, emptySet()).orEmpty()
        if (!shouldNotifyScheduledMailAttention(fingerprints, notified, canNotify(context))) {
            val remaining = notified intersect fingerprints
            if (remaining != notified) prefs.edit().putStringSet(key, remaining).apply()
            return
        }
        ensureChannels(context)
        val notification =
            NotificationCompat
                .Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_mail)
                .setContentTitle(context.getString(R.string.scheduled_mail_attention_title))
                .setContentText(context.getString(R.string.scheduled_mail_attention_body))
                .setContentIntent(openAppIntent(context))
                .setOnlyAlertOnce(true)
                .setAutoCancel(true)
                .build()
        try {
            manager.notify(SCHEDULED_MAIL_NOTIFICATION_ID, notification)
            prefs.edit().putStringSet(key, fingerprints).apply()
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    /**
     * Say that scheduled mail went out: a run usually happens with the app
     * closed. One notification a message, tagged with its queue id, so a later
     * run adds to what the user has yet to see rather than replacing it.
     */
    fun notifyScheduledMailSent(
        base: Context,
        sent: List<ScheduledMailSent>,
    ) {
        if (sent.isEmpty()) return
        val context = localizedAppContext(base)
        if (!canNotify(context)) return
        ensureChannels(context)
        val manager = NotificationManagerCompat.from(context)
        for (message in sent) {
            val text =
                if (message.subject.isBlank()) {
                    context.getString(R.string.scheduled_mail_sent_to, message.to)
                } else {
                    context.getString(R.string.scheduled_mail_sent_body, message.to, message.subject)
                }
            val notification =
                NotificationCompat
                    .Builder(context, CHANNEL_ID)
                    .setSmallIcon(R.drawable.ic_stat_mail)
                    .setContentTitle(context.getString(R.string.scheduled_mail_sent_title))
                    .setContentText(text)
                    .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                    .setContentIntent(openAppIntent(context))
                    .setAutoCancel(true)
                    .build()
            try {
                manager.notify(message.id, SCHEDULED_MAIL_SENT_NOTIFICATION_ID, notification)
            } catch (_: SecurityException) {
                // Notification permission can change after canNotify() checks it.
                return
            }
        }
    }

    fun notifyRefreshComplete(
        base: Context,
        refreshed: Int,
        skipped: Int,
        failed: Int,
    ) {
        // Notifications are built from service/application contexts, which carry
        // the per-app language only on API 33+ (where the platform applies it).
        // Below that the choice lives in prefs alone, so apply it here or the
        // shade speaks the device language while the UI speaks the app's.
        val context = localizedAppContext(base)
        if (!canNotify(context)) return
        ensureChannels(context)
        // Only the placeholder messages are in the generated helper; the one
        // without any is an ordinary string resource.
        val body =
            when (val key = backgroundRefreshSummaryKey(refreshed = refreshed, skipped = skipped, failed = failed)) {
                "mobile.refresh.noAccounts" -> {
                    context.getString(R.string.mobile_refresh_no_accounts)
                }

                else -> {
                    generatedIcuString(
                        context.resourceLanguageTag(),
                        key,
                        mapOf("refreshed" to refreshed, "skipped" to skipped, "failed" to failed),
                    )
                }
            }
        val notification =
            NotificationCompat
                .Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_mail)
                .setContentTitle(context.getString(R.string.mobile_android_refresh_complete))
                .setContentText(body)
                .setStyle(NotificationCompat.BigTextStyle().bigText(body))
                .setPriority(NotificationCompat.PRIORITY_DEFAULT)
                .setAutoCancel(true)
                .build()
        try {
            NotificationManagerCompat.from(context).notify(NOTIFICATION_ID, notification)
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    /** Posts new-mail notifications from a `mail.newMessages`-shaped detail
     *  object; no-op when the account is muted or the mail arrived inside the
     *  user's quiet hours (the core resolves both onto the detail). */
    fun notifyNewMail(
        context: Context,
        detail: JSONObject,
        profileId: String = LOCAL_PROFILE_ID,
    ) {
        if (detail.optBoolean("muted") || detail.optBoolean("quiet")) return
        notifyNewMail(context, parseNewMailBatch(detail).copy(profileId = profileId))
    }

    /** The profile whose app is in front, resumed, if any. */
    @Volatile
    var resumedProfileId: String? = null

    /** Whether [batch] arrives in the list the user is looking at, which
     *  shows it: no notification then, as in Gmail. */
    private fun shownOnScreen(batch: NewMailBatch): Boolean =
        resumedProfileId == batch.profileId &&
            batch.folder.equals("INBOX", ignoreCase = true) &&
            MailOnScreen.showsArrivalsOf(batch.accountId)

    /** One notification per arrival plus a group summary, the way the platform
     *  expects a mail client to report a batch: the summary collapses the lot
     *  under the account, and each child opens its own thread. */
    fun notifyNewMail(
        base: Context,
        batch: NewMailBatch,
    ) {
        val context = localizedAppContext(base)
        if (batch.items.isEmpty() || !canNotify(context) || shownOnScreen(batch)) return
        ensureChannels(context)
        val manager = NotificationManagerCompat.from(context)
        val groupKey = newMailGroupKey(batch.accountId, batch.profileId)
        // A server's mail can come twice: pushed, and as the open app's own
        // event. What the shade already shows is not posted, or alerted, again.
        val items =
            if (batch.profileId == LOCAL_PROFILE_ID) {
                batch.items
            } else {
                val showing = activeIds(context)
                // Remembered too, as the shade forgets a row dismissed or
                // acted on before the other copy came.
                synchronized(recentServerRows) {
                    batch.items.filter {
                        val id = newMailNotificationId(batch.accountId, it, batch.profileId)
                        // Who the profile is now, too: signed in again
                        // elsewhere, the same uid is other mail.
                        val key = "${ServerProfiles.identity(context, batch.profileId)}#$id"
                        id !in showing && recentServerRows.put(key, Unit) == null
                    }
                }
            }
        if (items.isEmpty()) return
        // Read the shade before posting: afterwards it also holds this batch,
        // and those lines would be counted a second time.
        val carriedOver = activeLines(context, groupKey)
        try {
            for (item in items) {
                manager.notify(
                    newMailNotificationId(batch.accountId, item, batch.profileId),
                    buildNewMailChild(context, batch, item, groupKey),
                )
            }
            // Posted last so its alert is the one the user hears (the children
            // are silenced via GROUP_ALERT_SUMMARY).
            manager.notify(
                newMailSummaryId(batch.accountId, batch.profileId),
                buildNewMailSummary(context, batch.copy(items = items), groupKey, carriedOver),
            )
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    /** Server mail posted lately, by row id: what came by push isn't posted
     *  again when the app's own event brings it, or the other way round. */
    private val recentServerRows =
        object : LinkedHashMap<String, Unit>() {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Unit>?): Boolean = size > RECENT_SERVER_ROWS
        }

    private const val RECENT_SERVER_ROWS = 500

    /** The ids of the rows the shade shows; none when it can't be read. */
    private fun activeIds(context: Context): Set<Int> =
        try {
            context
                .getSystemService(NotificationManager::class.java)
                .activeNotifications
                .map { it.id }
                .toSet()
        } catch (_: RuntimeException) {
            emptySet()
        }

    private fun buildNewMailChild(
        context: Context,
        batch: NewMailBatch,
        item: NewMailItem,
        groupKey: String,
    ): android.app.Notification {
        val fallback = context.getString(R.string.mobile_android_new_mail_arrived)
        val title =
            newMailChildTitle(
                item.from,
                batch.accountName,
                context.getString(R.string.mobile_android_new_mail_channel_name),
            )
        // Lock screens that hide sensitive content show this instead: who wrote
        // and about what, but never the body.
        val publicVersion =
            NotificationCompat
                .Builder(context, MAIL_CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_mail)
                .setContentTitle(title)
                .setContentText(item.subject.ifBlank { context.getString(R.string.mobile_android_new_mail_arrived) })
                .setGroup(groupKey)
                .build()
        return NotificationCompat
            .Builder(context, MAIL_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_mail)
            .setContentTitle(title)
            .setContentText(newMailChildText(item.subject, item.preview, fallback))
            .setStyle(
                NotificationCompat
                    .BigTextStyle()
                    .bigText(newMailChildBigText(item.subject, item.preview, fallback))
                    .setSummaryText(batch.accountName),
            ).setContentIntent(openAppIntent(context, batch.accountId, batch.folder, item.threadKey, batch.profileId))
            // Archive, mark-as-read, move and delete — whichever of them the user
            // kept in settings, see [newMailActions]. No reply: a reply needs a send queue
            // that survives being offline, which does not exist yet. All address
            // the thread by id, so a payload missing any part of it gets no
            // buttons rather than buttons that quietly do nothing.
            .apply {
                // First, ahead of the buttons that file the mail away: a code is
                // what the user opened the shade for.
                if (item.code.isNotEmpty()) {
                    addAction(copyCodeAction(context, item.code, newMailNotificationId(batch.accountId, item, batch.profileId)))
                }
                if (batch.accountId.isNotBlank() && batch.folder.isNotBlank() && item.threadKey.isNotBlank()) {
                    val id = newMailNotificationId(batch.accountId, item, batch.profileId)
                    val actions =
                        newMailActionsBesideCode(
                            newMailActions(batch.accountId, loadNotificationActions(context, batch.profileId)),
                            hasCode = item.code.isNotEmpty(),
                        )
                    if (NOTIFICATION_ACTION_ARCHIVE in actions) {
                        addAction(
                            archiveAction(
                                context,
                                profileId = batch.profileId,
                                accountId = batch.accountId,
                                folder = batch.folder,
                                threadKey = item.threadKey,
                                accountName = batch.accountName,
                                title = title,
                                notificationId = id,
                            ),
                        )
                    }
                    if (NOTIFICATION_ACTION_MARK_READ in actions) {
                        addAction(
                            markReadAction(
                                context,
                                profileId = batch.profileId,
                                accountId = batch.accountId,
                                folder = batch.folder,
                                threadKey = item.threadKey,
                                accountName = batch.accountName,
                                title = title,
                                notificationId = id,
                            ),
                        )
                    }
                    if (NOTIFICATION_ACTION_MOVE in actions) {
                        addAction(
                            moveAction(
                                context,
                                profileId = batch.profileId,
                                accountId = batch.accountId,
                                folder = batch.folder,
                                threadKey = item.threadKey,
                                accountName = batch.accountName,
                            ),
                        )
                    }
                    // Last, where a destructive button is least likely mis-tapped.
                    if (NOTIFICATION_ACTION_DELETE in actions) {
                        addAction(
                            deleteAction(
                                context,
                                profileId = batch.profileId,
                                accountId = batch.accountId,
                                folder = batch.folder,
                                threadKey = item.threadKey,
                                accountName = batch.accountName,
                                title = title,
                                notificationId = id,
                            ),
                        )
                    }
                }
            }.setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)
            .setGroup(groupKey)
            .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_SUMMARY)
            // The summary row this child contributes, carried on the child so a
            // later batch can read it back verbatim: the visible text is
            // "subject - preview", which would not match a freshly built line.
            .addExtras(
                android.os.Bundle().apply {
                    putString(EXTRA_SUMMARY_LINE, newMailInboxLine(item.from, item.subject))
                    // Which thread this row belongs to, so an action on any one
                    // row can find its siblings; see [cancelThreadRows].
                    putString(EXTRA_THREAD_KEY, item.threadKey)
                    // The local store's row: a server's mail isn't in it, and
                    // [reconcileNewMail], which asks that store, leaves it be.
                    newMailStoreKey(batch, item)?.takeIf { batch.profileId == LOCAL_PROFILE_ID }?.let { (folder, messageId) ->
                        putString(EXTRA_STORE_FOLDER, folder)
                        putString(EXTRA_STORE_MESSAGE_ID, messageId)
                    }
                },
            ).apply { if (item.date > 0) setWhen(item.date * 1000L) }
            .setAutoCancel(true)
            .build()
    }

    private fun buildNewMailSummary(
        context: Context,
        batch: NewMailBatch,
        groupKey: String,
        carriedOver: List<String>,
        /** A recount, not an arrival: the shade updates without alerting. */
        recount: Boolean = false,
    ): android.app.Notification {
        // Lines the user hasn't dismissed yet (read back from the shade) plus
        // this batch's, so the summary describes what is actually showing rather
        // than only the newest arrivals.
        val lines = (batch.items.map { newMailInboxLine(it.from, it.subject) } + carriedOver).distinct()
        val style = NotificationCompat.InboxStyle().setSummaryText(batch.accountName)
        lines.take(NEW_MAIL_SUMMARY_LINES).forEach { style.addLine(it) }
        return NotificationCompat
            .Builder(context, MAIL_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_mail)
            .setContentTitle(batch.accountName.ifBlank { context.getString(R.string.notify_new_message) })
            // `count` can exceed the listed messages when a batch is larger than
            // the detail carries; never report fewer than the shade is showing.
            .setContentText(
                generatedIcuString(
                    context.resourceLanguageTag(),
                    "notify.newMessageCount",
                    mapOf("count" to maxOf(batch.count, lines.size)),
                ),
            ).setStyle(style)
            .setContentIntent(openAppIntent(context, batch.accountId, batch.folder, profileId = batch.profileId))
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setGroup(groupKey)
            .setGroupSummary(true)
            .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_SUMMARY)
            .setOnlyAlertOnce(recount)
            .addExtras(
                android.os.Bundle().apply {
                    putString(EXTRA_SUMMARY_ACCOUNT_NAME, batch.accountName)
                    putString(EXTRA_SUMMARY_FOLDER, batch.folder)
                },
            ).setAutoCancel(true)
            .build()
    }

    /** Withdraws every row of [profileId], a server profile signed out,
     *  forgotten, or signed in again as someone else: its mail is no longer
     *  what the rows' buttons would act on. */
    fun cancelProfile(
        context: Context,
        profileId: String,
    ) {
        if (profileId == LOCAL_PROFILE_ID) return
        AndroidReminders.cancelFromServer(context, profileId)
        AndroidChatNotifications.cancelFromServer(context, profileId)
        val prefix = newMailGroupKey("", profileId)
        val manager = NotificationManagerCompat.from(context)
        try {
            context
                .getSystemService(NotificationManager::class.java)
                .activeNotifications
                .filter { it.notification.group?.startsWith(prefix) == true }
                .forEach { manager.cancel(it.id) }
        } catch (_: RuntimeException) {
            // Reading the shade back can be refused; the rows then stay.
        }
    }

    /** Cancels every row standing for the given thread, and returns their ids.
     *
     *  A notification is posted per arriving message, but Archive and Mark as
     *  read act on the whole thread: a reply that arrived alongside the message
     *  the user pressed the button on would otherwise stay in the shade
     *  advertising mail that is already filed or already read. */
    fun cancelThreadRows(
        context: Context,
        accountId: String,
        threadKey: String,
        profileId: String = LOCAL_PROFILE_ID,
    ): List<Int> {
        val manager = NotificationManagerCompat.from(context)
        val groupKey = newMailGroupKey(accountId, profileId)
        val ids =
            try {
                context
                    .getSystemService(NotificationManager::class.java)
                    .activeNotifications
                    .asSequence()
                    .filter { it.notification.group == groupKey }
                    .filter { (it.notification.flags and android.app.Notification.FLAG_GROUP_SUMMARY) == 0 }
                    .filter { it.notification.extras?.getString(EXTRA_THREAD_KEY) == threadKey }
                    .map { it.id }
                    .toList()
            } catch (_: RuntimeException) {
                // Reading the shade back is an enhancement; on any refusal the
                // caller still cancels the row that was pressed.
                emptyList()
            }
        ids.forEach { manager.cancel(it) }
        return ids
    }

    /** Queues a [reconcileNewMail] after something that can change what is
     *  unread: a sync, or a read, move or delete from the app. */
    fun requestReconcile(context: Context) {
        val appContext = context.applicationContext
        if (!reconcileQueued.compareAndSet(false, true)) return
        reconcileExecutor.execute {
            reconcileQueued.set(false)
            reconcileNewMail(appContext)
        }
    }

    /** Withdraws every new-mail row whose message is no longer unread, the way
     *  Gmail does: read, archived or deleted here, or — once a sync has brought
     *  the change in — on another device. Blocking; asks core.
     *
     *  The shade is compared against core's store rather than tracking each
     *  action, so every path that changes a message is covered alike. */
    fun reconcileNewMail(base: Context) {
        val context = localizedAppContext(base)
        val rows =
            try {
                context
                    .getSystemService(NotificationManager::class.java)
                    .activeNotifications
                    .mapNotNull { row ->
                        val notification = row.notification
                        val accountId = notification.group?.removePrefix(NEW_MAIL_GROUP_PREFIX)
                        val extras = notification.extras
                        if (accountId == null || accountId == notification.group) return@mapNotNull null
                        if ((notification.flags and android.app.Notification.FLAG_GROUP_SUMMARY) != 0) return@mapNotNull null
                        val folder = extras?.getString(EXTRA_STORE_FOLDER) ?: return@mapNotNull null
                        val messageId = extras.getString(EXTRA_STORE_MESSAGE_ID) ?: return@mapNotNull null
                        StoreRow(row.id, accountId, folder, messageId)
                    }
            } catch (_: RuntimeException) {
                return
            }
        if (rows.isEmpty()) return
        val stillUnread = stillUnreadRows(rows) ?: return
        val stale = rows.filterNot { it.key() in stillUnread }
        if (stale.isEmpty()) return
        val manager = NotificationManagerCompat.from(context)
        stale.forEach { manager.cancel(it.notificationId) }
        stale.groupBy { it.accountId }.forEach { (accountId, cancelled) ->
            val extras = summaryExtras(context, accountId)
            refreshNewMailSummary(
                context,
                accountId,
                // A summary posted before these extras existed still names the
                // account in its summary text.
                accountName =
                    extras?.getString(EXTRA_SUMMARY_ACCOUNT_NAME)
                        ?: extras?.getCharSequence(NotificationCompat.EXTRA_SUMMARY_TEXT)?.toString().orEmpty(),
                folder = extras?.getString(EXTRA_SUMMARY_FOLDER).orEmpty(),
                justCancelled = cancelled.map { it.notificationId },
            )
        }
    }

    private data class StoreRow(
        val notificationId: Int,
        val accountId: String,
        val folder: String,
        val messageId: String,
    ) {
        fun key(): Triple<String, String, String> = Triple(accountId, folder, messageId)
    }

    /** The rows core still holds unread, or null when it could not say — in
     *  which case nothing is withdrawn. */
    private fun stillUnreadRows(rows: List<StoreRow>): Set<Triple<String, String, String>>? {
        if (!MeronCoreNative.isLoaded()) return null
        val messages = JSONArray()
        rows.forEach {
            messages.put(
                JSONObject()
                    .put("account_id", it.accountId)
                    .put("folder_id", it.folder)
                    .put("message_id", it.messageId),
            )
        }
        val request =
            JSONObject()
                .put("id", 1)
                .put("method", "mail.stillUnread")
                .put("params", JSONObject().put("messages", messages))
        val unread =
            try {
                JSONObject(MeronCoreNative.invokeJson(request.toString()))
                    .optJSONObject("result")
                    ?.optJSONArray("unread")
            } catch (_: Exception) {
                null
            } ?: return null
        return (0 until unread.length())
            .mapNotNull { unread.optJSONObject(it) }
            .map { Triple(it.optString("account_id"), it.optString("folder_id"), it.optString("message_id")) }
            .toSet()
    }

    private fun summaryExtras(
        context: Context,
        accountId: String,
    ): android.os.Bundle? {
        val summaryId = newMailSummaryId(accountId)
        return try {
            context
                .getSystemService(NotificationManager::class.java)
                .activeNotifications
                .firstOrNull { it.id == summaryId }
                ?.notification
                ?.extras
        } catch (_: RuntimeException) {
            null
        }
    }

    /** Replaces the archived (or [deleted]) mail's row with an offer to put it
     *  back.
     *
     *  Posted into the same group as the mail it replaced, so the account's
     *  shade stays a single stack rather than sprouting a loose row. */
    fun notifyMovedWithUndo(
        base: Context,
        accountId: String,
        profileId: String = LOCAL_PROFILE_ID,
        accountName: String,
        folder: String,
        threadKey: String,
        title: String,
        notificationId: Int,
        deleted: Boolean = false,
    ) {
        val context = localizedAppContext(base)
        if (!canNotify(context)) return
        ensureChannels(context)
        val heading =
            if (deleted) R.string.mail_toast_thread_moved_to_trash else R.string.notification_archived_title
        val notification =
            NotificationCompat
                .Builder(context, MAIL_CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_mail)
                .setContentTitle(context.getString(heading))
                .setContentText(title)
                .setPriority(NotificationCompat.PRIORITY_LOW)
                .setGroup(newMailGroupKey(accountId, profileId))
                // Silent: the mail already alerted once, and the user is holding
                // the phone — they just pressed the button.
                .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_SUMMARY)
                .setOnlyAlertOnce(true)
                .setTimeoutAfter(UNDO_WINDOW_MS)
                .addExtras(android.os.Bundle().apply { putBoolean(EXTRA_ANCILLARY, true) })
                .addAction(
                    NotificationCompat
                        .Action
                        .Builder(
                            R.drawable.ic_action_undo,
                            context.getString(R.string.notification_action_undo),
                            notificationActionIntent(
                                context,
                                ACTION_UNDO_MOVE,
                                profileId,
                                accountId,
                                folder,
                                threadKey,
                                accountName,
                                title,
                                notificationId,
                            ),
                        ).build(),
                ).setAutoCancel(true)
                .build()
        try {
            NotificationManagerCompat.from(context).notify(undoNotificationId(notificationId), notification)
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    /** Tells the user an action did not take, naming the mail it was meant for
     *  so a retry is possible from the app. */
    fun notifyActionFailed(
        base: Context,
        accountId: String,
        profileId: String = LOCAL_PROFILE_ID,
        accountName: String,
        folder: String,
        threadKey: String,
        title: String,
        notificationId: Int,
        action: String,
    ) {
        val context = localizedAppContext(base)
        if (!canNotify(context)) return
        ensureChannels(context)
        // An archive that failed changed nothing, so its offer to undo would
        // undo nothing — drop it rather than leave it contradicting the failure
        // reported right beside it.
        NotificationManagerCompat.from(context).cancel(undoNotificationId(notificationId))
        val message =
            when (action) {
                ACTION_ARCHIVE -> context.getString(R.string.notification_archive_failed)
                ACTION_DELETE -> context.getString(R.string.notification_delete_failed)
                ACTION_MARK_READ -> context.getString(R.string.notification_mark_read_failed)
                else -> context.getString(R.string.notification_undo_failed)
            }
        val notification =
            NotificationCompat
                .Builder(context, MAIL_CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_mail)
                .setContentTitle(message)
                .setContentText(title)
                .setStyle(NotificationCompat.BigTextStyle().bigText(title))
                .setContentIntent(openAppIntent(context, accountId, folder, threadKey, profileId))
                .setPriority(NotificationCompat.PRIORITY_DEFAULT)
                .setGroup(newMailGroupKey(accountId, profileId))
                .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_SUMMARY)
                .addExtras(android.os.Bundle().apply { putBoolean(EXTRA_ANCILLARY, true) })
                .setAutoCancel(true)
                .build()
        try {
            NotificationManagerCompat.from(context).notify(actionFailedNotificationId(notificationId), notification)
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    /** Recounts the group summary after a row leaves the shade.
     *
     *  Android keeps a group summary showing even when its last child is gone,
     *  and its count would still describe the mail that was just handled. */
    fun refreshNewMailSummary(
        base: Context,
        accountId: String,
        accountName: String,
        folder: String,
        justCancelled: List<Int> = emptyList(),
        profileId: String = LOCAL_PROFILE_ID,
    ) {
        val context = localizedAppContext(base)
        if (!canNotify(context)) return
        val manager = NotificationManagerCompat.from(context)
        val groupKey = newMailGroupKey(accountId, profileId)
        // Cancelling is asynchronous: a row dismissed a moment ago can still be
        // in activeNotifications, and counting it would leave the summary
        // advertising mail the shade no longer shows.
        val remaining = activeLines(context, groupKey, justCancelled.toSet())
        if (remaining.isEmpty()) {
            manager.cancel(newMailSummaryId(accountId, profileId))
            return
        }
        val batch =
            NewMailBatch(
                accountId = accountId,
                accountName = accountName,
                folder = folder,
                count = remaining.size,
                items = emptyList(),
                profileId = profileId,
            )
        try {
            manager.notify(
                newMailSummaryId(accountId, profileId),
                buildNewMailSummary(context, batch, groupKey, remaining, recount = true),
            )
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    /** Inbox lines for the group's notifications that are still showing, newest
     *  first. Read from the shade rather than remembered in-process, because a
     *  background sync posts from a worker that doesn't outlive the batch. */
    private fun activeLines(
        context: Context,
        groupKey: String,
        excludedIds: Set<Int> = emptySet(),
    ): List<String> =
        try {
            context
                .getSystemService(NotificationManager::class.java)
                .activeNotifications
                .asSequence()
                .filterNot { it.id in excludedIds }
                .map { it.notification }
                .filter { it.group == groupKey && (it.flags and android.app.Notification.FLAG_GROUP_SUMMARY) == 0 }
                .filterNot { it.extras?.getBoolean(EXTRA_ANCILLARY) == true }
                .sortedByDescending { it.`when` }
                .mapNotNull { notification ->
                    val extras = notification.extras ?: return@mapNotNull null
                    val line =
                        extras.getString(EXTRA_SUMMARY_LINE) ?: run {
                            val title = extras.getCharSequence(NotificationCompat.EXTRA_TITLE)?.toString().orEmpty()
                            val text = extras.getCharSequence(NotificationCompat.EXTRA_TEXT)?.toString().orEmpty()
                            newMailInboxLine(title, text)
                        }
                    line.ifBlank { null }
                }.toList()
        } catch (_: RuntimeException) {
            // Reading the shade back is an enhancement, not the notification
            // itself: on any refusal fall back to this batch's lines alone.
            emptyList()
        }

    fun openAppIntent(
        context: Context,
        accountId: String = "",
        folder: String = "",
        threadKey: String = "",
        profileId: String = LOCAL_PROFILE_ID,
        /** Set by a row's Move button: also asks where to move the conversation. */
        move: Boolean = false,
        accountName: String = "",
    ): PendingIntent {
        val intent =
            Intent(context, ComposeMainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
                // A blank thread key still navigates: the group summary targets
                // the account's folder, and only the thread is left unopened.
                if (accountId.isNotBlank() && folder.isNotBlank()) {
                    putExtra(EXTRA_ACCOUNT_ID, accountId)
                    putExtra(EXTRA_FOLDER, folder)
                    putExtra(EXTRA_THREAD_KEY, threadKey)
                    if (profileId != LOCAL_PROFILE_ID) {
                        putExtra(EXTRA_PROFILE_ID, profileId)
                        putExtra(EXTRA_PROFILE_IDENTITY, ServerProfiles.identity(context, profileId).orEmpty())
                    }
                    if (move) {
                        putExtra(EXTRA_MOVE, true)
                        putExtra(EXTRA_MOVE_ACCOUNT_NAME, accountName)
                    }
                }
            }
        // Extras don't tell pending intents apart, so the Move button needs a
        // request code of its own beside the row's tap.
        val scope = listOf(notificationScope(accountId, profileId), folder, threadKey).joinToString("|")
        return PendingIntent.getActivity(
            context,
            (if (move) "move|$scope" else scope).hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }
}

/** Most lines an expanded group summary lists; beyond this the shade elides
 *  them anyway and `count` in the collapsed line carries the total. */
const val NEW_MAIL_SUMMARY_LINES = 6

/** Read a `mail.newMessages` detail into a batch.
 *
 *  `messages` carries one entry per arrival, mail and feed alike. A core older
 *  than the per-message payload sends only the top-level summary fields, which
 *  degrade to a single notification for the batch. */
fun parseNewMailBatch(detail: JSONObject): NewMailBatch {
    val accountId = detail.optString("account")
    val listed = detail.optJSONArray("messages")
    val items =
        if (listed != null && listed.length() > 0) {
            (0 until listed.length()).mapNotNull { index ->
                listed.optJSONObject(index)?.let { entry ->
                    NewMailItem(
                        uid = entry.optLong("uid"),
                        itemKey = entry.optString("itemKey"),
                        from = entry.optString("from"),
                        subject = entry.optString("subject"),
                        preview = entry.optString("preview"),
                        threadKey = entry.optString("threadKey"),
                        date = entry.optLong("date"),
                        // optString turns a JSON null into the text "null".
                        code = if (entry.isNull("code")) "" else entry.optString("code"),
                    )
                }
            }
        } else {
            listOf(
                NewMailItem(
                    uid = 0,
                    from = detail.optString("from"),
                    subject = detail.optString("subject"),
                    preview = detail.optString("preview"),
                    threadKey = detail.optString("threadKey"),
                    date = 0,
                    code = if (detail.isNull("code")) "" else detail.optString("code"),
                ),
            )
        }
    return NewMailBatch(
        accountId = accountId,
        accountName = detail.optString("accountName"),
        folder = detail.optString("folder"),
        count = detail.optInt("count", items.size),
        items = items,
    )
}

/** Notifications for one account share a group, so the shade collapses that
 *  account's arrivals under a single summary instead of interleaving accounts. */
fun newMailGroupKey(
    accountId: String,
    profileId: String = LOCAL_PROFILE_ID,
): String = "$NEW_MAIL_GROUP_PREFIX${notificationScope(accountId, profileId)}"

/** What tells one profile's account apart from another's in the shade: the
 *  account alone for the local profile, as it always was, so rows already
 *  posted keep their ids; for a server, its profile too, since two servers
 *  can hold the same account id. */
fun notificationScope(
    accountId: String,
    profileId: String,
): String = if (profileId == LOCAL_PROFILE_ID) accountId else "$SERVER_SCOPE_PREFIX$profileId/$accountId"

private const val SERVER_SCOPE_PREFIX = "profile:"

private const val NEW_MAIL_GROUP_PREFIX = "jp.nonbili.meron.NEW_MAIL:"

/** The core store row a notification stands for, as `mail.stillUnread` takes
 *  it: mail by folder and UID, a feed entry by its subscription (the item's
 *  thread key) and entry key. Null for a payload carrying neither, which
 *  cannot be checked and so is left to the user. */
fun newMailStoreKey(
    batch: NewMailBatch,
    item: NewMailItem,
): Pair<String, String>? =
    when {
        accountIdIsRss(batch.accountId) -> {
            (item.threadKey to item.itemKey).takeIf { item.threadKey.isNotBlank() && item.itemKey.isNotBlank() }
        }

        item.uid > 0 && batch.folder.isNotBlank() -> {
            batch.folder to item.uid.toString()
        }

        else -> {
            null
        }
    }

/** Stable per-message id: re-posting the same mail (a retried sync, a push and
 *  a periodic refresh racing) updates its notification instead of stacking a
 *  duplicate. A feed entry has no UID but carries its own key, scoped by its
 *  feed the way core scopes the stored row — an entry key is a hash of the
 *  GUID, unique only within one subscription, and two feeds can syndicate the
 *  same post. Only a payload with neither falls back to the thread key, which
 *  cannot separate two same-titled entries of one feed. */
fun newMailNotificationId(
    accountId: String,
    item: NewMailItem,
    profileId: String = LOCAL_PROFILE_ID,
): Int = scopedNotificationId(notificationScope(accountId, profileId), item)

private fun scopedNotificationId(
    accountId: String,
    item: NewMailItem,
): Int =
    if (item.uid > 0) {
        "$accountId#uid:${item.uid}".hashCode()
    } else if (item.itemKey.isNotBlank()) {
        "$accountId#item:${item.threadKey}#${item.itemKey}".hashCode()
    } else {
        "$accountId#thread:${item.threadKey}#${item.subject}".hashCode()
    }

fun newMailSummaryId(
    accountId: String,
    profileId: String = LOCAL_PROFILE_ID,
): Int = "${notificationScope(accountId, profileId)}#summary".hashCode()

/** Sender, or the account when the envelope carried no From at all. */
fun newMailChildTitle(
    from: String,
    accountName: String,
    fallback: String = "New mail",
): String = from.trim().ifBlank { accountName.trim().ifBlank { fallback } }

/** Collapsed line: subject and the start of the body, the way the shade shows a
 *  message before it is expanded. */
fun newMailChildText(
    subject: String,
    preview: String,
    fallback: String = "New mail arrived",
): String {
    val parts = listOf(subject, preview).map { it.trim() }.filter { it.isNotEmpty() }
    return parts.joinToString(" - ").ifBlank { fallback }
}

/** Expanded body: the subject on its own line above the body snippet, so the
 *  mail is readable without opening the app. */
fun newMailChildBigText(
    subject: String,
    preview: String,
    fallback: String = "New mail arrived",
): String {
    val parts = listOf(subject, preview).map { it.trim() }.filter { it.isNotEmpty() }
    return parts.joinToString("\n").ifBlank { fallback }
}

/** Whether a new-mail row offers Archive and Delete. A feed item has nowhere
 *  to be filed — core keeps no archive or trash folder for an RSS account, and
 *  `mail.archive` and `mail.delete` do not route feed threads — so feeds get
 *  Mark as read alone. Matches the mail list, where an RSS row can be neither
 *  archive-swiped nor deleted. */
fun newMailSupportsArchive(accountId: String): Boolean = !accountIdIsRss(accountId)

/** The buttons a new-mail row carries: those the user [enabled] in settings,
 *  less the ones this account cannot perform. */
fun newMailActions(
    accountId: String,
    enabled: Set<String>,
): Set<String> =
    if (newMailSupportsArchive(accountId)) {
        enabled
    } else {
        enabled - setOf(NOTIFICATION_ACTION_ARCHIVE, NOTIFICATION_ACTION_MOVE, NOTIFICATION_ACTION_DELETE)
    }

/** Android shows three buttons at most, and "Copy code" takes one. With all
 *  three of the user's own enabled, one has to go, and which is decided here
 *  rather than left to the system dropping whatever comes last: mark-as-read,
 *  since copying the code is as good as having read the mail, while the others
 *  are how the user gets rid of it. Without it, archive: Move can do the same. */
fun newMailActionsBesideCode(
    actions: Set<String>,
    hasCode: Boolean,
): Set<String> =
    when {
        !hasCode || actions.size <= 2 -> actions
        NOTIFICATION_ACTION_MARK_READ in actions -> actions - NOTIFICATION_ACTION_MARK_READ
        else -> actions - NOTIFICATION_ACTION_ARCHIVE
    }

/** One summary row: who wrote, and about what. */
fun newMailInboxLine(
    from: String,
    subject: String,
): String {
    val parts = listOf(from, subject).map { it.trim() }.filter { it.isNotEmpty() }
    return parts.joinToString(" - ")
}

internal fun Context.resourceLanguageTag(): String {
    val configuration = resources.configuration
    val locale =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            configuration.locales.takeIf { !it.isEmpty }?.get(0)
        } else {
            @Suppress("DEPRECATION")
            configuration.locale
        }
    return catalogLanguageTag(locale ?: Locale.ENGLISH)
}

/** A scheduled message one run sent: its queue id, recipients and subject. */
data class ScheduledMailSent(
    val id: String,
    val to: String,
    val subject: String,
)
