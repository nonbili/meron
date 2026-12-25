package jp.nonbili.meron

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.RemoteInput
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import jp.nonbili.meron.ui.ChatOnScreen
import jp.nonbili.meron.ui.LOCAL_PROFILE_ID
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit

/** What a `chat.arrived` event says: a chat's newest message, and how many
 *  there are that the user was told of and hasn't read. */
internal data class ChatArrival(
    val accountId: String,
    val chatId: Long,
    val title: String,
    val count: Int,
    val messageId: Long,
    val sender: String,
    val text: String,
    val kind: String,
    val canSend: Boolean,
)

private fun parseChatArrival(detail: JSONObject) =
    ChatArrival(
        accountId = detail.optString("account_id"),
        chatId = detail.optLong("chat_id"),
        title = detail.optString("title"),
        count = detail.optInt("count", 1),
        messageId = detail.optLong("message_id"),
        sender = detail.optString("sender"),
        text = detail.optString("text"),
        kind = detail.optString("kind"),
        canSend = detail.optBoolean("can_send"),
    )

internal fun chatNotificationTitle(
    arrival: ChatArrival,
    fallback: String,
): String {
    val title = arrival.title.ifBlank { fallback }
    return if (arrival.count > 1) "$title (${arrival.count})" else title
}

/** [kind] is what the message is in words, for one without any of its own. */
internal fun chatNotificationText(
    arrival: ChatArrival,
    kind: String,
    fallback: String,
): String {
    val words = arrival.text.ifBlank { kind.ifBlank { fallback } }
    return if (arrival.sender.isBlank()) words else "${arrival.sender}: $words"
}

/** What was read or is gone, as a `chat.settled` event says. Without a chat it
 *  is about the whole account. */
internal data class ChatSettlement(
    val accountId: String,
    val chatId: Long,
    /** The messages that are still unread. */
    val left: List<Long>,
    /** The last message it knows of, or 0. */
    val until: Long = 0,
) {
    /** Whether it takes away the notification that shows [messageId]. One of no
     *  message (0) says that a reply wasn't sent, and has its only copy: that is
     *  for the user to dismiss. One pushed late doesn't take away what came
     *  after it, which the open app may have heard of first. */
    fun covers(
        accountId: String,
        chatId: Long,
        messageId: Long,
    ): Boolean = messageId != 0L && accountId == this.accountId && (this.chatId == 0L || (chatId == this.chatId && messageId !in left && (until == 0L || messageId <= until)))
}

private fun parseChatSettlement(detail: JSONObject): ChatSettlement {
    val left = detail.optJSONArray("left") ?: JSONArray()
    return ChatSettlement(
        accountId = detail.optString("account_id"),
        chatId = detail.optLong("chat_id"),
        left = (0 until left.length()).map { left.optLong(it) },
        until = detail.optLong("until"),
    )
}

/** Whether [messageId] is among the [unread] unread ones of a chat's messages,
 *  newest first, each with whether it counts as one: this account's own don't.
 *  One that can't be told is taken to be. */
internal fun isChatMessageUnread(
    messages: List<Pair<Long, Boolean>>,
    messageId: Long,
    unread: Long,
): Boolean {
    var left = unread
    for ((id, counts) in messages) {
        if (id == messageId) return true
        if (counts && --left <= 0) return false
    }
    return true
}

private const val TAG = "MeronChats"
private const val CHANNEL_ID = "meron_chats"

/** The tag says which chat it is, so one number does for all. */
private const val NOTIFICATION_ID = 1

private const val EXTRA_CHAT_ACCOUNT = "jp.nonbili.meron.extra.CHAT_ACCOUNT"
private const val EXTRA_CHAT_ID = "jp.nonbili.meron.extra.CHAT_ID"
private const val EXTRA_CHAT_MESSAGE = "jp.nonbili.meron.extra.CHAT_MESSAGE"

/** The server profile whose chat it is, and who that reaches; none for a chat
 *  of the local profile. */
private const val EXTRA_CHAT_PROFILE = AndroidNotificationService.EXTRA_PROFILE_ID
private const val EXTRA_CHAT_IDENTITY = AndroidNotificationService.EXTRA_PROFILE_IDENTITY
private const val EXTRA_CHAT_TITLE = "jp.nonbili.meron.extra.CHAT_TITLE"
private const val ACTION_CHAT_REPLY = "jp.nonbili.meron.action.CHAT_REPLY"
private const val ACTION_CHAT_READ = "jp.nonbili.meron.action.CHAT_READ"
private const val KEY_REPLY = "reply"

/** How long a push waits for its notification to be posted. */
private const val PUSH_WAIT_SECONDS = 5L

/** The most messages looked through for one that is on screen. */
private const val MAX_READ_BACK = 200L

/** How often marking a chat read is tried on a server that can't be reached. */
private const val MAX_READ_ATTEMPTS = 5

/** Notifications of messages on chat services: one a chat, with its newest
 *  message, for as long as that is unread. Hears of them from the core, whoever
 *  keeps it running: the app, the live push service or a background sync. Those
 *  of a server profile come from its server, pushed or heard by its open app. */
object AndroidChatNotifications {
    /** Off the core's thread, which a look at the shade could hold up; one at a
     *  time, so that a chat read while its notification is on the way loses it. */
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "meron-chat-notifications") }

    /** Asks servers what is still unread, which can take long: not on [worker],
     *  which other notifications wait for. */
    private val serverReads = Executors.newSingleThreadExecutor { Thread(it, "meron-chat-reads") }

    /** What [serverReads] is yet to ask about: a profile, and an account or all. */
    private val toReconcile = ConcurrentHashMap.newKeySet<Pair<String, String>>()

    /** The chat a notification opens, from the intent it was tapped with. */
    fun targetOf(intent: Intent): Pair<String, Long>? {
        val account = intent.getStringExtra(EXTRA_CHAT_ACCOUNT)?.takeIf { it.isNotBlank() } ?: return null
        return (account to intent.getLongExtra(EXTRA_CHAT_ID, 0)).takeIf { it.second != 0L }
    }

    fun onCoreEvent(
        context: Context,
        name: String,
        detail: JSONObject,
        profileId: String = LOCAL_PROFILE_ID,
    ) {
        queue(context, name, detail, profileId)
    }

    /** One that [profileId]'s server pushed: the process may be gone soon after
     *  this returns, so it waits. */
    fun onPush(
        context: Context,
        name: String,
        detail: JSONObject,
        profileId: String,
    ) {
        runCatching { queue(context, name, detail, profileId)?.get(PUSH_WAIT_SECONDS, TimeUnit.SECONDS) }
    }

    private fun queue(
        context: Context,
        name: String,
        detail: JSONObject,
        profileId: String,
    ): Future<*>? {
        val step: () -> Unit =
            when (name) {
                "chat.arrived" -> ({ arrived(context, detail, profileId) })

                "chat.settled" -> ({ settled(context, detail, profileId) })

                "chat.changed" -> return queueReconcile(context, detail.optString("account_id"), profileId)

                // A server's events were missed until now.
                "gateway.streamOpened" -> return queueReconcile(context, "", profileId)

                else -> return null
            }
        return worker.submit { runCatching(step).onFailure { Log.w(TAG, "$name: ${it.message}") } }
    }

    private fun queueReconcile(
        context: Context,
        accountId: String,
        profileId: String,
    ): Future<*>? {
        val about = profileId to accountId
        if (!toReconcile.add(about)) return null
        return (if (profileId == LOCAL_PROFILE_ID) worker else serverReads).submit {
            // First, so that what changes from here on is looked at again.
            toReconcile.remove(about)
            runCatching { reconcile(context, accountId, profileId) }.onFailure { Log.w(TAG, "reconcile: ${it.message}") }
        }
    }

    /** Whether chat notifications can be seen: allowed, and their channel not
     *  muted. */
    fun canShow(context: Context): Boolean {
        if (!AndroidNotificationService.canNotify(context) || !NotificationManagerCompat.from(context).areNotificationsEnabled()) return false
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return true
        val channel = context.getSystemService(NotificationManager::class.java).getNotificationChannel(CHANNEL_ID)
        return channel == null || channel.importance != NotificationManager.IMPORTANCE_NONE
    }

    /** Withdraws those of [profileId]'s server, signed out of or forgotten. */
    fun cancelFromServer(
        context: Context,
        profileId: String,
    ) {
        worker.execute {
            runCatching { shown(context).filter { it.profileId == profileId }.forEach { cancel(context, it) } }
        }
    }

    /** The last heard of from servers, by whose they are and which message. An
     *  open app may hear of one that is pushed as well. */
    private val heardFromServer =
        object : LinkedHashMap<String, Unit>() {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Unit>?): Boolean = size > 200
        }

    internal fun tag(
        accountId: String,
        chatId: Long,
        profileId: String,
    ) = "chat:${notificationScope(accountId, profileId)}:$chatId"

    internal fun cancel(
        context: Context,
        accountId: String,
        chatId: Long,
        profileId: String,
    ) = NotificationManagerCompat.from(context).cancel(tag(accountId, chatId, profileId), NOTIFICATION_ID)

    private class Shown(
        val profileId: String,
        val tag: String?,
        val id: Int,
        val accountId: String,
        val chatId: Long,
        val messageId: Long,
    )

    private fun shown(context: Context): List<Shown> =
        context
            .getSystemService(NotificationManager::class.java)
            .activeNotifications
            .mapNotNull { row ->
                val extras = row.notification.extras
                val account = extras?.getString(EXTRA_CHAT_ACCOUNT) ?: return@mapNotNull null
                val profile = extras.getString(EXTRA_CHAT_PROFILE) ?: LOCAL_PROFILE_ID
                Shown(profile, row.tag, row.id, account, extras.getLong(EXTRA_CHAT_ID), extras.getLong(EXTRA_CHAT_MESSAGE))
            }

    private fun arrived(
        context: Context,
        detail: JSONObject,
        profileId: String,
    ) {
        val arrival = parseChatArrival(detail)
        if (profileId != LOCAL_PROFILE_ID) {
            val identity = ServerProfiles.identity(context, profileId) ?: return
            if (heardFromServer.put("$identity#${arrival.accountId}#${arrival.messageId}", Unit) != null) return
            // One pushed late, after the open app heard of a newer one.
            val tag = tag(arrival.accountId, arrival.chatId, profileId)
            if (shown(context).any { it.tag == tag && it.messageId > arrival.messageId }) return
        }
        if (detail.optBoolean("quiet") || ChatOnScreen.shows(arrival.accountId, arrival.chatId)) return
        post(localizedAppContext(context), arrival, profileId)
    }

    private fun settled(
        context: Context,
        detail: JSONObject,
        profileId: String,
    ) {
        val settled = parseChatSettlement(detail)
        shown(context)
            .filter { it.profileId == profileId && settled.covers(it.accountId, it.chatId, it.messageId) }
            .forEach { cancel(context, it) }
    }

    private fun cancel(
        context: Context,
        shown: Shown,
    ) = NotificationManagerCompat.from(context).cancel(shown.tag, shown.id)

    /** The core only withdraws what it announced since it was started, and the
     *  shade outlives it. */
    private fun reconcile(
        context: Context,
        accountId: String,
        profileId: String,
    ) {
        val showing = shown(context).filter { it.profileId == profileId && it.messageId != 0L && (accountId.isEmpty() || it.accountId == accountId) }
        if (showing.isEmpty()) return
        val ask: (String, JSONObject) -> JSONObject? =
            if (profileId == LOCAL_PROFILE_ID) {
                { method, params -> invokeChat(method, params).optJSONObject("result") }
            } else {
                val identity = ServerProfiles.identity(context, profileId) ?: return
                val answer = { method: String, params: JSONObject ->
                    runBlocking { ServerCalls.invoke(context, profileId, identity, method, params) }?.optJSONObject("result")
                }
                answer
            }
        val accounts = ask("chat.accounts", JSONObject())?.optJSONArray("accounts")?.objects() ?: return
        val silent = accounts.filter { it.optBoolean("muted") || it.optBoolean("paused") }.map { it.optString("id") }.toSet()
        // Leaves out the archived ones.
        val chats =
            ask("chat.list", JSONObject())
                ?.optJSONArray("chats")
                ?.objects()
                ?.associateBy { it.optString("account_id") to it.optLong("id") } ?: return
        val gone = showing.filter { it.accountId in silent || !isNews(chats[it.accountId to it.chatId], it, ask) }
        if (gone.isEmpty()) return
        worker.execute {
            runCatching {
                // Not a newer one that took its place meanwhile.
                val now = shown(context).associateBy { it.tag }
                gone.filter { now[it.tag]?.messageId == it.messageId }.forEach { cancel(context, it) }
            }
        }
    }

    private fun JSONArray.objects(): List<JSONObject> = (0 until length()).mapNotNull { optJSONObject(it) }

    /** Whether the user would still want to hear of what is [shown], as the
     *  core has it (ChatStore::is_news). */
    private fun isNews(
        chat: JSONObject?,
        shown: Shown,
        ask: (String, JSONObject) -> JSONObject?,
    ): Boolean {
        val unread = chat?.optLong("unread") ?: 0
        if (chat == null || unread <= 0 || chat.optBoolean("muted")) return false
        // The service may count only mentions, so the count doesn't tell how far
        // back the unread messages go.
        if (chat.optBoolean("mentions_only")) return chat.optLong("unread_mentions") > 0
        val params =
            JSONObject()
                .put("account_id", shown.accountId)
                .put("chat_id", shown.chatId)
                .put("limit", minOf(unread + 20, MAX_READ_BACK))
        // One that can't be looked up stays.
        val messages = ask("chat.messages", params)?.optJSONArray("messages")?.objects() ?: return true
        // Somebody joining is no message.
        return isChatMessageUnread(
            messages.map { it.optLong("id") to (!it.optBoolean("outgoing") && it.isNull("notice")) },
            shown.messageId,
            unread,
        )
    }

    private fun ensureChannel(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL_ID, context.getString(R.string.chats_title), NotificationManager.IMPORTANCE_HIGH),
        )
    }

    private fun kindWords(
        context: Context,
        kind: String,
    ): String =
        when (kind) {
            "photo" -> R.string.chats_media_photo
            "video" -> R.string.chats_media_video
            "audio" -> R.string.chats_media_audio
            "voice" -> R.string.chats_media_voice
            "sticker" -> R.string.chats_media_sticker
            "animation" -> R.string.chats_media_animation
            "file" -> R.string.chats_media_file
            "poll" -> R.string.chats_poll
            "contact" -> R.string.chats_contact
            "location" -> R.string.chats_location
            "view_once" -> R.string.chats_view_once
            else -> null
        }?.let(context::getString).orEmpty()

    private fun builder(
        context: Context,
        accountId: String,
        chatId: Long,
        messageId: Long,
        profileId: String,
    ): NotificationCompat.Builder {
        ensureChannel(context)
        val open =
            Intent(context, ComposeMainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
                putExtra(EXTRA_CHAT_ACCOUNT, accountId)
                putExtra(EXTRA_CHAT_ID, chatId)
                putProfile(context, profileId)
            }
        return NotificationCompat
            .Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_mail)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .setContentIntent(
                PendingIntent.getActivity(
                    context,
                    tag(accountId, chatId, profileId).hashCode(),
                    open,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                ),
            ).addExtras(
                Bundle().apply {
                    putString(EXTRA_CHAT_ACCOUNT, accountId)
                    putLong(EXTRA_CHAT_ID, chatId)
                    putLong(EXTRA_CHAT_MESSAGE, messageId)
                    if (profileId != LOCAL_PROFILE_ID) putString(EXTRA_CHAT_PROFILE, profileId)
                },
            )
    }

    private fun Intent.putProfile(
        context: Context,
        profileId: String,
    ): Intent {
        if (profileId == LOCAL_PROFILE_ID) return this
        return putExtra(EXTRA_CHAT_PROFILE, profileId)
            .putExtra(EXTRA_CHAT_IDENTITY, ServerProfiles.identity(context, profileId).orEmpty())
    }

    private fun show(
        context: Context,
        tag: String,
        notification: android.app.Notification,
    ) {
        if (!AndroidNotificationService.canNotify(context)) return
        try {
            NotificationManagerCompat.from(context).notify(tag, NOTIFICATION_ID, notification)
        } catch (_: SecurityException) {
            // Notification permission can change after canNotify() checks it.
        }
    }

    private fun post(
        context: Context,
        arrival: ChatArrival,
        profileId: String,
    ) {
        val fallback = context.getString(R.string.chats_title)
        val title = chatNotificationTitle(arrival, fallback)
        val text = chatNotificationText(arrival, kindWords(context, arrival.kind), fallback)
        val built =
            builder(context, arrival.accountId, arrival.chatId, arrival.messageId, profileId)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        if (arrival.canSend) built.addAction(replyAction(context, arrival, profileId))
        built.addAction(
            R.drawable.ic_action_mark_read,
            context.getString(R.string.notification_action_mark_read),
            actionIntent(context, ACTION_CHAT_READ, arrival, profileId, PendingIntent.FLAG_IMMUTABLE),
        )
        show(context, tag(arrival.accountId, arrival.chatId, profileId), built.build())
    }

    /** Says that a reply may not have gone out, and what it was. */
    internal fun notSent(
        base: Context,
        accountId: String,
        chatId: Long,
        title: String,
        text: String,
        reason: Int,
        profileId: String,
    ) {
        val context = localizedAppContext(base)
        val words = "${context.getString(reason)}: $text"
        val built =
            // Of no message, so it stays when the chat is read: the words are nowhere else.
            builder(context, accountId, chatId, 0, profileId)
                .setContentTitle(title)
                .setContentText(words)
                .setStyle(NotificationCompat.BigTextStyle().bigText(words))
        // One of its own, or the chat's next message would take its place.
        show(context, "${tag(accountId, chatId, profileId)}:unsent:${System.currentTimeMillis()}", built.build())
    }

    private fun replyAction(
        context: Context,
        arrival: ChatArrival,
        profileId: String,
    ): NotificationCompat.Action {
        val label = context.getString(R.string.chats_reply)
        // The system puts what was typed in it.
        val mutable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        return NotificationCompat
            .Action
            .Builder(R.drawable.ic_stat_mail, label, actionIntent(context, ACTION_CHAT_REPLY, arrival, profileId, mutable))
            .addRemoteInput(RemoteInput.Builder(KEY_REPLY).setLabel(label).build())
            .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
            .setShowsUserInterface(false)
            .build()
    }

    private fun actionIntent(
        context: Context,
        action: String,
        arrival: ChatArrival,
        profileId: String,
        flags: Int,
    ): PendingIntent =
        PendingIntent.getBroadcast(
            context,
            tag(arrival.accountId, arrival.chatId, profileId).hashCode(),
            Intent(context, AndroidChatActionReceiver::class.java)
                .setAction(action)
                .putExtra(EXTRA_CHAT_ACCOUNT, arrival.accountId)
                .putExtra(EXTRA_CHAT_ID, arrival.chatId)
                .putExtra(EXTRA_CHAT_MESSAGE, arrival.messageId)
                .putExtra(EXTRA_CHAT_TITLE, arrival.title)
                .putProfile(context, profileId),
            PendingIntent.FLAG_UPDATE_CURRENT or flags,
        )
}

/** Runs a `chat.*` command in the app's own core, which must be configured. */
internal fun invokeChat(
    method: String,
    params: JSONObject,
): JSONObject =
    JSONObject(
        MeronCoreNative.invokeJson(
            JSONObject()
                .put("id", 1)
                .put("method", method)
                .put("params", params)
                .toString(),
        ),
    )

/** The Reply and Mark as read buttons. A receiver may not outlast the few
 *  seconds connecting can take, so a worker does what they say. */
class AndroidChatActionReceiver : BroadcastReceiver() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        val account = intent.getStringExtra(EXTRA_CHAT_ACCOUNT) ?: return
        val chat = intent.getLongExtra(EXTRA_CHAT_ID, 0)
        val profile = intent.getStringExtra(EXTRA_CHAT_PROFILE) ?: LOCAL_PROFILE_ID
        val reply =
            if (intent.action == ACTION_CHAT_REPLY) {
                val typed = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(KEY_REPLY)?.toString()
                typed?.takeIf { it.isNotBlank() } ?: return
            } else {
                ""
            }
        AndroidChatNotifications.cancel(context, account, chat, profile)
        val request =
            OneTimeWorkRequestBuilder<AndroidChatActionWorker>()
                .setInputData(
                    workDataOf(
                        EXTRA_CHAT_PROFILE to profile,
                        EXTRA_CHAT_IDENTITY to intent.getStringExtra(EXTRA_CHAT_IDENTITY).orEmpty(),
                        EXTRA_CHAT_ACCOUNT to account,
                        EXTRA_CHAT_ID to chat,
                        EXTRA_CHAT_MESSAGE to intent.getLongExtra(EXTRA_CHAT_MESSAGE, 0),
                        EXTRA_CHAT_TITLE to intent.getStringExtra(EXTRA_CHAT_TITLE).orEmpty(),
                        // As much as a worker is sure to be given.
                        KEY_REPLY to reply.take(MAX_REPLY),
                    ),
                ).apply {
                    if (profile != LOCAL_PROFILE_ID) {
                        setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                    }
                    // Before Android 12 an expedited one needs a notification of its own.
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
                }.build()
        WorkManager
            .getInstance(context)
            .enqueueUniqueWork("meron-chat-action:${AndroidChatNotifications.tag(account, chat, profile)}", ExistingWorkPolicy.APPEND_OR_REPLACE, request)
    }

    private companion object {
        const val MAX_REPLY = 2_000
    }
}

class AndroidChatActionWorker(
    appContext: Context,
    workerParams: WorkerParameters,
) : CoroutineWorker(appContext, workerParams) {
    private val profile get() = inputData.getString(EXTRA_CHAT_PROFILE) ?: LOCAL_PROFILE_ID

    /** Runs a command where the chat is; null once signed out of there. */
    private suspend fun run(
        method: String,
        params: JSONObject,
    ): JSONObject? {
        if (profile == LOCAL_PROFILE_ID) return invokeChat(method, params)
        return ServerCalls.invoke(applicationContext, profile, inputData.getString(EXTRA_CHAT_IDENTITY).orEmpty(), method, params)
    }

    override suspend fun doWork(): Result {
        if (profile == LOCAL_PROFILE_ID) {
            if (!MeronCoreNative.isLoaded()) return Result.success()
            MeronCoreNative.initJson(applicationContext.filesDir.absolutePath, MeronDbKey.get(applicationContext))
        }
        val account = inputData.getString(EXTRA_CHAT_ACCOUNT).orEmpty()
        val chat = inputData.getLong(EXTRA_CHAT_ID, 0)
        val title = inputData.getString(EXTRA_CHAT_TITLE).orEmpty()
        val reply = inputData.getString(KEY_REPLY).orEmpty()
        val params = JSONObject().put("account_id", account)
        val message = inputData.getLong(EXTRA_CHAT_MESSAGE, 0)

        fun notSent(reason: Int) {
            // Signed out of there, or in as someone else: what was written is
            // no longer for whoever has the phone to see.
            val signedIn =
                profile == LOCAL_PROFILE_ID ||
                    ServerProfiles.signedIn(applicationContext, profile, inputData.getString(EXTRA_CHAT_IDENTITY).orEmpty()) != null
            if (signedIn) AndroidChatNotifications.notSent(applicationContext, account, chat, title, reply, reason, profile)
        }

        // Whoever answers has read it.
        val read = run("chat.markRead", JSONObject(params.toString()).put("message_id", message))
        val unread = read != null && logError("chat.markRead", read)
        if (reply.isEmpty()) {
            // A server out of reach for now; the notification is gone already.
            val again = unread && isTransient(read) && runAttemptCount < MAX_READ_ATTEMPTS
            return if (again) Result.retry() else Result.success()
        }
        // Stopped halfway, it may have been sent.
        if (runAttemptCount > 0) {
            notSent(R.string.chats_uncertain)
            return Result.success()
        }
        val sent = run("chat.send", params.put("chat_id", chat).put("text", reply))
        when {
            sent == null -> notSent(R.string.chats_failed)

            // A server may have got it, and its answer been lost.
            logError("chat.send", sent) -> notSent(if (isTransient(sent)) R.string.chats_uncertain else R.string.chats_failed)
        }
        return Result.success()
    }

    private fun isTransient(answer: JSONObject?): Boolean = answer?.optJSONObject("error")?.optBoolean("transient") == true

    private fun logError(
        method: String,
        answer: JSONObject,
    ): Boolean {
        val error = answer.optJSONObject("error") ?: return false
        Log.w(TAG, "$method: ${redactMessage(error.optString("message"))}")
        return true
    }
}
