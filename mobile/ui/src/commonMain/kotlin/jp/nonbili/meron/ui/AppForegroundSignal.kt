package jp.nonbili.meron.ui

import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow

/** Bridges the platform "app returned to foreground" lifecycle event into the
 *  shared composition. iOS calls [signal] from `willEnterForegroundNotification`
 *  and Android from `onStart`; the app collects [events] to refresh mail
 *  immediately — on iOS instead of waiting for the next poll tick, on Android to
 *  pick up whatever the background worker stored while the activity was gone.
 *  Replays nothing and drops on overflow, so a missed collector never queues a
 *  stale refresh. */
object AppForegroundSignal {
    private val _events =
        MutableSharedFlow<Unit>(
            replay = 0,
            extraBufferCapacity = 1,
            onBufferOverflow = BufferOverflow.DROP_OLDEST,
        )

    val events: SharedFlow<Unit> = _events

    fun signal() {
        _events.tryEmit(Unit)
    }
}

/** Bridges the platform "notification permission dialog answered" event into the
 *  shared composition so permission-gated UI (Settings row, mail-screen banner)
 *  updates as soon as the user responds instead of on the next app restart. */
object NotificationPermissionSignal {
    private val _events =
        MutableSharedFlow<Unit>(
            replay = 0,
            extraBufferCapacity = 1,
            onBufferOverflow = BufferOverflow.DROP_OLDEST,
        )

    val events: SharedFlow<Unit> = _events

    fun signal() {
        _events.tryEmit(Unit)
    }
}

/** Which accounts' new inbox mail the app's mail list shows as it is now,
 *  for notifiers outside the composition: arrivals the user is looking at
 *  get no notification, as in Gmail. Whether the app is in front at all is
 *  the platform's to check. */
object MailOnScreen {
    @kotlin.concurrent.Volatile
    private var shows: ((String) -> Boolean)? = null

    fun showsArrivalsOf(accountId: String): Boolean = shows?.invoke(accountId) == true

    internal fun publish(predicate: (String) -> Boolean) {
        shows = predicate
    }

    internal fun withdraw(predicate: (String) -> Boolean) {
        if (shows === predicate) shows = null
    }
}

/** The chat whose newest messages the user is looking at, in the app in front:
 *  what comes in there gets no notification. */
object ChatOnScreen {
    @kotlin.concurrent.Volatile
    private var shown: ChatRef? = null

    fun shows(
        accountId: String,
        chatId: Long,
    ): Boolean = shown == ChatRef(accountId, chatId)

    internal fun publish(chat: ChatRef) {
        shown = chat
    }

    internal fun withdraw(chat: ChatRef) {
        if (shown == chat) shown = null
    }
}
