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
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import jp.nonbili.meron.ui.ChatOnScreen
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors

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
) {
    /** Whether it takes away the notification that shows [messageId]. One of no
     *  message (0) says that a reply wasn't sent, and has its only copy: that is
     *  for the user to dismiss. */
    fun covers(
        accountId: String,
        chatId: Long,
        messageId: Long,
    ): Boolean = messageId != 0L && accountId == this.accountId && (this.chatId == 0L || (chatId == this.chatId && messageId !in left))
}

private fun parseChatSettlement(detail: JSONObject): ChatSettlement {
    val left = detail.optJSONArray("left") ?: JSONArray()
    return ChatSettlement(
        accountId = detail.optString("account_id"),
        chatId = detail.optLong("chat_id"),
        left = (0 until left.length()).map { left.optLong(it) },
    )
}

private const val TAG = "MeronChats"
private const val CHANNEL_ID = "meron_chats"

/** The tag says which chat it is, so one number does for all. */
private const val NOTIFICATION_ID = 1

private const val EXTRA_CHAT_ACCOUNT = "jp.nonbili.meron.extra.CHAT_ACCOUNT"
private const val EXTRA_CHAT_ID = "jp.nonbili.meron.extra.CHAT_ID"
private const val EXTRA_CHAT_MESSAGE = "jp.nonbili.meron.extra.CHAT_MESSAGE"
private const val EXTRA_CHAT_TITLE = "jp.nonbili.meron.extra.CHAT_TITLE"
private const val ACTION_CHAT_REPLY = "jp.nonbili.meron.action.CHAT_REPLY"
private const val ACTION_CHAT_READ = "jp.nonbili.meron.action.CHAT_READ"
private const val KEY_REPLY = "reply"

/** Notifications of messages on chat services: one a chat, with its newest
 *  message, for as long as that is unread. Hears of them from the core, whoever
 *  keeps it running: the app, the live push service or a background sync. */
object AndroidChatNotifications {
    /** Off the core's thread, which a look at the shade could hold up; one at a
     *  time, so that a chat read while its notification is on the way loses it. */
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "meron-chat-notifications") }

    /** The chat a notification opens, from the intent it was tapped with. */
    fun targetOf(intent: Intent): Pair<String, Long>? {
        val account = intent.getStringExtra(EXTRA_CHAT_ACCOUNT)?.takeIf { it.isNotBlank() } ?: return null
        return (account to intent.getLongExtra(EXTRA_CHAT_ID, 0)).takeIf { it.second != 0L }
    }

    fun onCoreEvent(
        context: Context,
        name: String,
        detail: JSONObject,
    ) {
        val step: () -> Unit =
            when (name) {
                "chat.arrived" -> ({ arrived(context, detail) })
                "chat.settled" -> ({ settled(context, detail) })
                "chat.changed" -> ({ reconcile(context, detail.optString("account_id")) })
                else -> return
            }
        worker.execute { runCatching(step).onFailure { Log.w(TAG, "$name: ${it.message}") } }
    }

    private fun tag(
        accountId: String,
        chatId: Long,
    ) = "chat:$accountId:$chatId"

    internal fun cancel(
        context: Context,
        accountId: String,
        chatId: Long,
    ) = NotificationManagerCompat.from(context).cancel(tag(accountId, chatId), NOTIFICATION_ID)

    private class Shown(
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
                Shown(row.tag, row.id, account, extras.getLong(EXTRA_CHAT_ID), extras.getLong(EXTRA_CHAT_MESSAGE))
            }

    private fun arrived(
        context: Context,
        detail: JSONObject,
    ) {
        val arrival = parseChatArrival(detail)
        if (detail.optBoolean("quiet") || ChatOnScreen.shows(arrival.accountId, arrival.chatId)) return
        post(localizedAppContext(context), arrival)
    }

    private fun settled(
        context: Context,
        detail: JSONObject,
    ) {
        val settled = parseChatSettlement(detail)
        shown(context)
            .filter { settled.covers(it.accountId, it.chatId, it.messageId) }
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
    ) {
        val showing = shown(context).filter { it.messageId != 0L && (accountId.isEmpty() || it.accountId == accountId) }
        if (showing.isEmpty()) return
        val unread =
            listOf(false, true)
                .flatMap { archived ->
                    val answer = invokeChat("chat.list", JSONObject().put("archived", archived))
                    val chats = answer.optJSONObject("result")?.optJSONArray("chats") ?: return
                    (0 until chats.length()).map { chats.getJSONObject(it) }
                }.filter { it.optLong("unread") > 0 }
                .map { it.optString("account_id") to it.optLong("id") }
                .toSet()
        showing.filter { (it.accountId to it.chatId) !in unread }.forEach { cancel(context, it) }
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
    ): NotificationCompat.Builder {
        ensureChannel(context)
        val open =
            Intent(context, ComposeMainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
                putExtra(EXTRA_CHAT_ACCOUNT, accountId)
                putExtra(EXTRA_CHAT_ID, chatId)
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
                    tag(accountId, chatId).hashCode(),
                    open,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                ),
            ).addExtras(
                Bundle().apply {
                    putString(EXTRA_CHAT_ACCOUNT, accountId)
                    putLong(EXTRA_CHAT_ID, chatId)
                    putLong(EXTRA_CHAT_MESSAGE, messageId)
                },
            )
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
    ) {
        val fallback = context.getString(R.string.chats_title)
        val title = chatNotificationTitle(arrival, fallback)
        val text = chatNotificationText(arrival, kindWords(context, arrival.kind), fallback)
        val built =
            builder(context, arrival.accountId, arrival.chatId, arrival.messageId)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        if (arrival.canSend) built.addAction(replyAction(context, arrival))
        built.addAction(
            R.drawable.ic_action_mark_read,
            context.getString(R.string.notification_action_mark_read),
            actionIntent(context, ACTION_CHAT_READ, arrival, PendingIntent.FLAG_IMMUTABLE),
        )
        show(context, tag(arrival.accountId, arrival.chatId), built.build())
    }

    /** Says that a reply may not have gone out, and what it was. */
    internal fun notSent(
        base: Context,
        accountId: String,
        chatId: Long,
        title: String,
        text: String,
        reason: Int,
    ) {
        val context = localizedAppContext(base)
        val words = "${context.getString(reason)}: $text"
        val built =
            // Of no message, so it stays when the chat is read: the words are nowhere else.
            builder(context, accountId, chatId, 0)
                .setContentTitle(title)
                .setContentText(words)
                .setStyle(NotificationCompat.BigTextStyle().bigText(words))
        // One of its own, or the chat's next message would take its place.
        show(context, "${tag(accountId, chatId)}:unsent:${System.currentTimeMillis()}", built.build())
    }

    private fun replyAction(
        context: Context,
        arrival: ChatArrival,
    ): NotificationCompat.Action {
        val label = context.getString(R.string.chats_reply)
        // The system puts what was typed in it.
        val mutable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        return NotificationCompat
            .Action
            .Builder(R.drawable.ic_stat_mail, label, actionIntent(context, ACTION_CHAT_REPLY, arrival, mutable))
            .addRemoteInput(RemoteInput.Builder(KEY_REPLY).setLabel(label).build())
            .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
            .setShowsUserInterface(false)
            .build()
    }

    private fun actionIntent(
        context: Context,
        action: String,
        arrival: ChatArrival,
        flags: Int,
    ): PendingIntent =
        PendingIntent.getBroadcast(
            context,
            tag(arrival.accountId, arrival.chatId).hashCode(),
            Intent(context, AndroidChatActionReceiver::class.java)
                .setAction(action)
                .putExtra(EXTRA_CHAT_ACCOUNT, arrival.accountId)
                .putExtra(EXTRA_CHAT_ID, arrival.chatId)
                .putExtra(EXTRA_CHAT_MESSAGE, arrival.messageId)
                .putExtra(EXTRA_CHAT_TITLE, arrival.title),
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
        val reply =
            if (intent.action == ACTION_CHAT_REPLY) {
                val typed = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(KEY_REPLY)?.toString()
                typed?.takeIf { it.isNotBlank() } ?: return
            } else {
                ""
            }
        AndroidChatNotifications.cancel(context, account, chat)
        val request =
            OneTimeWorkRequestBuilder<AndroidChatActionWorker>()
                .setInputData(
                    workDataOf(
                        EXTRA_CHAT_ACCOUNT to account,
                        EXTRA_CHAT_ID to chat,
                        EXTRA_CHAT_MESSAGE to intent.getLongExtra(EXTRA_CHAT_MESSAGE, 0),
                        EXTRA_CHAT_TITLE to intent.getStringExtra(EXTRA_CHAT_TITLE).orEmpty(),
                        // As much as a worker is sure to be given.
                        KEY_REPLY to reply.take(MAX_REPLY),
                    ),
                ).apply {
                    // Before Android 12 an expedited one needs a notification of its own.
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
                }.build()
        WorkManager
            .getInstance(context)
            .enqueueUniqueWork("meron-chat-action:$account:$chat", ExistingWorkPolicy.APPEND_OR_REPLACE, request)
    }

    private companion object {
        const val MAX_REPLY = 2_000
    }
}

class AndroidChatActionWorker(
    appContext: Context,
    workerParams: WorkerParameters,
) : CoroutineWorker(appContext, workerParams) {
    override suspend fun doWork(): Result {
        if (!MeronCoreNative.isLoaded()) return Result.success()
        MeronCoreNative.initJson(applicationContext.filesDir.absolutePath, MeronDbKey.get(applicationContext))
        val account = inputData.getString(EXTRA_CHAT_ACCOUNT).orEmpty()
        val chat = inputData.getLong(EXTRA_CHAT_ID, 0)
        val title = inputData.getString(EXTRA_CHAT_TITLE).orEmpty()
        val reply = inputData.getString(KEY_REPLY).orEmpty()
        val params = JSONObject().put("account_id", account)
        val message = inputData.getLong(EXTRA_CHAT_MESSAGE, 0)
        // Whoever answers has read it.
        val read = invokeChat("chat.markRead", JSONObject(params.toString()).put("message_id", message))
        logError("chat.markRead", read)
        if (reply.isEmpty()) return Result.success()
        // Stopped halfway, it may have been sent.
        if (runAttemptCount > 0) {
            AndroidChatNotifications.notSent(applicationContext, account, chat, title, reply, R.string.chats_uncertain)
            return Result.success()
        }
        val sent = invokeChat("chat.send", params.put("chat_id", chat).put("text", reply))
        if (logError("chat.send", sent)) {
            AndroidChatNotifications.notSent(applicationContext, account, chat, title, reply, R.string.chats_failed)
        }
        return Result.success()
    }

    private fun logError(
        method: String,
        answer: JSONObject,
    ): Boolean {
        val error = answer.optJSONObject("error") ?: return false
        Log.w(TAG, "$method: ${redactMessage(error.optString("message"))}")
        return true
    }
}
