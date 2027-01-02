package jp.nonbili.meron.ui

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.SnackbarDuration
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.io.encoding.ExperimentalEncodingApi

/** Whether mail can be kept to send later, and what waits. */
@Composable
private fun ScheduledMailEffects(state: MeronMobileState) {
    with(state) {
        LaunchedEffect(core, coreLoaded) {
            sendLaterOffered = false
            guestsOffered = false
            if (coreLoaded) {
                sendLaterOffered = withContext(ioDispatcher) { core.remote?.sendsLater() ?: true }
                // A server from before events had guests would drop them unsaid.
                guestsOffered = withContext(ioDispatcher) { core.offers(MobileCommand.CalendarGuestSender) }
            }
        }

        LaunchedEffect(core, coreLoaded, scheduledMailRevision) {
            if (!coreLoaded) return@LaunchedEffect
            try {
                // A server from before it sent mail later has no queue to list.
                if (!withContext(ioDispatcher) { core.offers(MobileCommand.ScheduledList) }) {
                    scheduledMessages = emptyList()
                    scheduledLoadError = null
                    return@LaunchedEffect
                }
                scheduledMessages = withContext(ioDispatcher) { MobileMailCommandClient(core).scheduledMessages() }
                scheduledLoadError = null
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                scheduledLoadError = failure.message
            }
        }

        // Android runs the outbox in a worker of its own, and a Meron server
        // for its users. Elsewhere (iOS) mail to an event's guests goes out
        // while the app is open.
        LaunchedEffect(core, coreLoaded) {
            if (coreLoaded && platformName != "android" && core.remote == null) runOutbox()
        }
    }
}

/** How long to leave the outbox alone after a run that left mail due. */
private const val OUTBOX_RETRY_SECONDS = 30L

/** Send what the outbox has as it comes due, until cancelled. */
private suspend fun MeronMobileState.runOutbox() {
    val client = MobileMailCommandClient(core)
    var ran = false
    while (true) {
        val seen = scheduledMailRevision
        val queue = runCatching { withContext(ioDispatcher) { client.scheduledNext() } }.getOrElse { if (it is CancellationException) throw it else null }
        // Could not be read: asked again in a while.
        if (queue == null) {
            delay(OUTBOX_RETRY_SECONDS * 1000)
            continue
        }
        val wait = queue.nextAt?.let { it - currentTimeMillis() / 1000 }
        if (wait != null && wait <= 0 && !ran) {
            runCatching { withContext(ioDispatcher) { client.runScheduled(queue.dueAccounts) } }.onFailure { if (it is CancellationException) throw it }
            ran = true
            continue
        }
        // Until it is due, or it changes: a run just made changes it too.
        val pause = if (ran && wait != null) maxOf(wait, OUTBOX_RETRY_SECONDS) else wait
        if (pause == null) {
            snapshotFlow { scheduledMailRevision }.first { it != seen }
        } else {
            withTimeoutOrNull(pause * 1000) { snapshotFlow { scheduledMailRevision }.first { it != seen } }
        }
        ran = false
    }
}

/** Core events: refresh whatever on screen they touch, and route core logs to the platform logger. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalEncodingApi::class, ExperimentalComposeUiApi::class)
@Composable
internal fun CoreEventSubscription(
    state: MeronMobileState,
) {
    ScheduledMailEffects(state)
    with(state) {
        // A server sign-in's redirect, finished once its server session is
        // open: the activity that began it may since have been recreated.
        LaunchedEffect(core, coreLoaded) {
            val session = core.remote
            if (!coreLoaded || session == null) return@LaunchedEffect
            ServerOAuthRedirects.pending.collect { redirect ->
                if (redirect != null &&
                    redirect.session.sameSession(session) &&
                    ServerOAuthRedirects.pending.compareAndSet(redirect, null)
                ) {
                    finishServerSignIn(redirect)
                }
            }
        }

        DisposableEffect(state) {
            val predicate: (String) -> Boolean = { inboxListShowsArrivals(it) }
            MailOnScreen.publish(predicate)
            onDispose { MailOnScreen.withdraw(predicate) }
        }

        DisposableEffect(core, coreLoaded) {
            val handle =
                if (coreLoaded) {
                    core.events().subscribe { event ->
                        if (event.name.startsWith("chat.") && chatsAvailable) scope.launch { chats.on(event) }
                        when (event.name) {
                            "scheduled.changed" -> {
                                scope.launch { scheduledMailRevision++ }
                            }

                            "sync.status" -> {
                                scope.launch {
                                    deviceSync.acceptStatus(deviceSyncJson.decodeFromString<DeviceSyncStatus>(event.detailJson))
                                }
                            }

                            "sync.applied" -> {
                                scope.launch {
                                    applyDeviceSync(deviceSyncJson.decodeFromString<DeviceSyncApplied>(event.detailJson))
                                }
                            }

                            "mail.newMessages" -> {
                                if (!liveMailPushEnabled) {
                                    mobileHost.notifyNewMail(event.detailJson)
                                }
                                val eventAccount = event.detailJson.jsonStringValue("account")
                                val eventFolder = event.detailJson.jsonStringValue("folder")
                                scope.launch {
                                    reloadVisibleMailboxFor(eventAccount, eventFolder)
                                    refreshKanbanColumnsForMailEvent(eventAccount, eventFolder)
                                    refreshOpenThreadFor(eventAccount)
                                    refreshPersonFor(eventAccount)
                                    recountPeopleFor(eventAccount)
                                    // An account not on screen keeps its unread
                                    // counts current too.
                                    refreshFolderCountsFor(eventAccount)
                                }
                            }

                            "mail.synced" -> {
                                val eventAccount = event.detailJson.jsonStringValue("account")
                                val eventFolder = event.detailJson.jsonStringValue("folder")
                                scope.launch {
                                    reloadVisibleMailboxFor(eventAccount, eventFolder)
                                    refreshKanbanColumnsForMailEvent(eventAccount, eventFolder)
                                    refreshOpenThreadFor(eventAccount)
                                    refreshPersonFor(eventAccount)
                                    recountPeopleFor(eventAccount)
                                    // An account not on screen keeps its unread
                                    // counts current too.
                                    refreshFolderCountsFor(eventAccount)
                                }
                            }

                            // A mailbox changed outside the UI — a notification's
                            // Archive or Mark as read. The mail is already gone
                            // from the server, so the open list is stale in
                            // exactly the way a sync would have corrected.
                            "mail.mailboxChanged" -> {
                                val eventAccount = event.detailJson.jsonStringValue("account")
                                val eventFolder = event.detailJson.jsonStringValue("folder")
                                scope.launch {
                                    reloadVisibleMailboxFor(eventAccount, eventFolder)
                                    refreshKanbanColumnsForMailEvent(eventAccount, eventFolder)
                                    refreshOpenThreadFor(eventAccount)
                                    refreshPersonFor(eventAccount)
                                    recountPeopleFor(eventAccount)
                                    // An account not on screen keeps its unread
                                    // counts current too.
                                    refreshFolderCountsFor(eventAccount)
                                }
                            }

                            // A Sent copy the provider filed seconds after SMTP
                            // returned, too late for the reload the send itself
                            // ran. It adds a message to its conversation, so the
                            // row's count (which spans folders) is one short. It
                            // names no folder: the row sits in whichever mailbox
                            // holds the conversation, so every column of the
                            // account re-reads.
                            "mail.sentCopyCached" -> {
                                val eventAccount = event.detailJson.jsonStringValue("account")
                                scope.launch {
                                    reloadVisibleMailboxFor(eventAccount, "")
                                    refreshKanbanColumnsForAccount(eventAccount)
                                    refreshOpenThreadFor(eventAccount)
                                    refreshPersonFor(eventAccount)
                                    recountPeopleFor(eventAccount)
                                }
                            }

                            // The deferred sync tail (body prefetch, Sent/Drafts
                            // headers) never changes the open folder's thread
                            // list, so only the open thread needs a refresh —
                            // reloading the list here would reset pagination.
                            "mail.tailSynced" -> {
                                val eventAccount = event.detailJson.jsonStringValue("account")
                                scope.launch {
                                    refreshOpenThreadFor(eventAccount)
                                    refreshPersonFor(eventAccount)
                                    recountPeopleFor(eventAccount)
                                    refreshPeopleFor(eventAccount)
                                }
                            }

                            // Synced calendars, task lists and address books
                            // changed: whatever shows them reads again.
                            "calendar.changed", "caldav.changed" -> {
                                scope.launch {
                                    if (event.name == "caldav.changed") loadCalendarAccounts()
                                    loadSyncedCalendars()
                                    if (screen == Screen.Calendar) loadCalendar()
                                }
                            }

                            "tasks.changed" -> {
                                val method = event.detailJson.jsonStringValue("method")
                                scope.launch {
                                    selectedCoreThread?.id?.let { loadThreadTask(it) }
                                    if (screen == Screen.Tasks) refreshTasksAfterChange(method)
                                    // The calendar shows tasks due, too.
                                    if (screen == Screen.Calendar && tasksEnabled) loadCalendar()
                                }
                            }

                            "googleTasks.changed" -> {
                                scope.launch { loadGoogleTasksAccounts() }
                            }

                            "carddav.changed" -> {
                                addressBooksVersion++
                            }

                            "account.needsReconnect" -> {
                                refreshAccountReconnectState(event.detailJson.jsonStringValue("account"))
                            }

                            // On a server profile: a mailbox or a setting
                            // changed, on this device or another, or the event
                            // stream opened again.
                            "gateway.accountChanged", "gateway.prefsChanged", "gateway.streamOpened" -> {
                                onGatewayEvent(event.name, event.detailJson)
                                // What was sent while the stream was down.
                                if (event.name == "gateway.streamOpened") {
                                    scope.launch {
                                        scheduledMailRevision++
                                        if (chatsAvailable) chats.catchUp()
                                    }
                                }
                            }

                            "error" -> {
                                // Watcher/runtime failures are regular core events,
                                // not `log` events. Keep them visible in Logcat and
                                // the redacted on-device diagnostic log.
                                Log.e("core/event", event.detailJson.jsonStringValue("message"))
                            }

                            "log" -> {
                                // Surface Rust core logs through the platform logger
                                // (os_log / Logcat); they'd otherwise be invisible
                                // on device.
                                val tag = "core/" + event.detailJson.jsonStringValue("tag")
                                val message = event.detailJson.jsonStringValue("message")
                                when (event.detailJson.jsonStringValue("level")) {
                                    "DEBUG" -> Log.d(tag, message)
                                    "INFO" -> Log.i(tag, message)
                                    "WARN" -> Log.w(tag, message)
                                    else -> Log.e(tag, message)
                                }
                                // A core panic aborts the process right after
                                // this line, so mark it here; the JVM crash
                                // handler never runs for a native abort.
                                if (tag == "core/panic") {
                                    mobileHost.noteCoreCrash(message)
                                }
                            }
                        }
                    }
                } else {
                    null
                }
            onDispose { handle?.close() }
        }
    }
}

/** Background and foreground sync, kept in step with the app's switches. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalEncodingApi::class, ExperimentalComposeUiApi::class)
@Composable
internal fun CoreSyncEffects(
    state: MeronMobileState,
) {
    with(state) {
        // Before anything syncs: Google grants refresh with the app's
        // own client, and task-list sync follows the Tasks switch.
        LaunchedEffect(coreLoaded) {
            if (!coreLoaded) return@LaunchedEffect
            readOrKeep(Unit) { deviceSync.refreshStatus() }
            configureCoreOAuth()
            loadSyncedCalendars()
            loadAppConstants()
        }
        // The core's Tasks switch pauses task-list sync: kept in step with
        // the app's however it changes, a restored backup included.
        LaunchedEffect(coreLoaded, tasksEnabled) {
            if (coreLoaded) mirrorTasksEnabled()
        }
        // The open conversation's Tasks button shows whether it has an open task.
        LaunchedEffect(coreLoaded, tasksEnabled, selectedCoreThread?.id) {
            val threadId = selectedCoreThread?.id
            if (!coreLoaded || !tasksEnabled || threadId == null || threadIdIsRss(threadId)) return@LaunchedEffect
            loadThreadTask(threadId)
        }
        // Calendars, task lists and Google Tasks at their own intervals while
        // the app is open, as desktop's sidecar polls them. The first round
        // waits for the screen's own reads.
        // Only while the app is on screen: in the background the platform's
        // refresh worker syncs, if the user allows it.
        val pollLifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
        LaunchedEffect(coreLoaded, calendarEnabled, tasksEnabled, pollLifecycle) {
            if (!coreLoaded || (!calendarEnabled && !tasksEnabled)) return@LaunchedEffect
            val lastRun = mutableMapOf<String, Long>()
            pollLifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                delay(5_000)
                while (true) {
                    pollSyncServices(lastRun)
                    delay(60_000)
                }
            }
        }
        // The badges of the smart folders that list people, which the folders'
        // own counts don't tell.
        LaunchedEffect(coreLoaded, customViews, foldersByAccount) {
            recountPeople()
        }
        // What was read or moved in a thread opened from a list of people, or
        // from someone's conversation, shows on coming back to it.
        LaunchedEffect(screen) {
            when (screen) {
                Screen.Mail -> reloadPeople()
                Screen.Person -> people.loadMessages()
                else -> Unit
            }
        }
        LaunchedEffect(liveMailPushEnabled) {
            mobileHost.syncLiveMailPush(liveMailPushEnabled)
        }
        LaunchedEffect(backgroundSyncEnabled) {
            mobileHost.syncBackgroundRefresh(backgroundSyncEnabled)
        }
        // Foreground poll for platforms without a real background channel (iOS):
        // re-sync the visible mailbox on the chosen interval while the app is
        // open. Honors "Off" (interval 0). The timer suspends with the app and
        // resumes on return; the foreground signal below covers the gap after a
        // long suspension.
        if (!mobileHost.supportsBackgroundPush) {
            LaunchedEffect(pollIntervalMinutes, coreLoaded) {
                if (!coreLoaded || pollIntervalMinutes <= 0) return@LaunchedEffect
                while (true) {
                    delay(pollIntervalMinutes * 60_000L)
                    syncCoreThreads(
                        accountOverride = selectedCoreAccountId,
                        folderOverride = selectedCoreFolder,
                        syncFirst = true,
                    )
                }
            }
        }
        // Refresh the visible mailbox whenever the app comes back to the
        // foreground. Something else kept mail arriving while it was away —
        // Android's background worker, iOS's poll — and on Android the activity
        // may have been stopped for all of it, leaving the list showing what was
        // on screen when the user left even though the store has moved on. A
        // store re-read closes most of that gap. iOS goes to the network only
        // when its poll is on (that fetch reaches the other accounts too). On
        // Android the worker runs at most every 15 minutes, or not at all, so
        // every account's inbox is fetched quietly as well, unless live push
        // already keeps them current.
        LaunchedEffect(coreLoaded, pollIntervalMinutes) {
            if (!coreLoaded) return@LaunchedEffect
            AppForegroundSignal.events.collect {
                val fetchVisible = !mobileHost.supportsBackgroundPush && pollIntervalMinutes > 0
                syncCoreThreads(
                    accountOverride = selectedCoreAccountId,
                    folderOverride = selectedCoreFolder,
                    syncFirst = fetchVisible,
                )
                if (mobileHost.supportsBackgroundPush) syncOtherAccountsInBackground(skipAccountId = null)
            }
        }
        LaunchedEffect(Unit) {
            NotificationPermissionSignal.events.collect {
                notificationPermissionGranted = mobileHost.notificationsEnabled()
            }
        }
    }
}

/** Startup reads, incoming links and notifications, and the status snackbar. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalEncodingApi::class, ExperimentalComposeUiApi::class)
@Composable
internal fun AppStartupEffects(
    state: MeronMobileState,
    incomingMailtoDraft: ComposeDraft?,
    onMailtoDraftConsumed: () -> Unit,
    incomingOAuthCallbackUrl: String?,
    onOAuthCallbackConsumed: () -> Unit,
    incomingNotificationThreadTarget: NotificationThreadTarget?,
    onNotificationThreadTargetConsumed: () -> Unit,
) {
    with(state) {
        LaunchedEffect(storageClearConfirming) {
            if (storageClearConfirming) {
                delay(4_000)
                storageClearConfirming = false
            }
        }

        LaunchedEffect(status, statusIsError) {
            if (status.isNotBlank()) {
                snackbarHost.showSnackbar(
                    message = status,
                    withDismissAction = statusIsError,
                    duration = if (statusIsError) SnackbarDuration.Indefinite else SnackbarDuration.Short,
                )
                if (statusIsError) status = ""
            }
        }

        // A `mailto:` link can arrive before the core has answered with the
        // accounts and the app-wide signature — on a cold start it usually
        // does. Composing then would seed a draft from an empty account list
        // and record that it has no signature, so this waits for both.
        LaunchedEffect(incomingMailtoDraft, initialAccountsLoaded, appSignatureLoaded) {
            if (!initialAccountsLoaded || !appSignatureLoaded) return@LaunchedEffect
            incomingMailtoDraft?.let { draft ->
                openMailtoCompose(draft) {
                    onMailtoDraftConsumed()
                    status = trs("mobile.status.composeDraftLoaded")
                }
            }
        }

        LaunchedEffect(incomingOAuthCallbackUrl) {
            incomingOAuthCallbackUrl?.let { rawUrl ->
                handleOAuthCallback(rawUrl)
                onOAuthCallbackConsumed()
            }
        }

        LaunchedEffect(incomingNotificationThreadTarget) {
            incomingNotificationThreadTarget?.let { target ->
                openNotificationThread(target)
                onNotificationThreadTargetConsumed()
            }
        }

        // Load persisted accounts once on startup so they survive app restarts.
        LaunchedEffect(Unit) {
            if (coreLoaded && coreAccounts.isEmpty()) {
                listAccounts()
            } else if (!coreLoaded) {
                initialAccountsLoaded = true
            }
            // The proxy lives in the core store, so it needs a read of its own.
            loadAppProxy()
            loadAppSignature()
            loadRemoteImageSenders()
            loadAlertDefaults()
            loadDetectOneTimeCodes()
            loadQuietHours()
        }

        // Restore the persisted mailbox from the local store. If it was never
        // synced and is on screen, fetch it as on any other folder open.
        LaunchedEffect(coreAccounts) {
            if (coreAccounts.isNotEmpty() && coreThreads.isEmpty()) {
                val openingMailbox = screen == Screen.Mail && visibleMailboxKey == null
                if (openingMailbox || activeMailboxLoadKey == null) {
                    syncCoreThreads(syncFirst = false, syncUnfetched = openingMailbox)
                }
            }
        }

        LaunchedEffect(coreAccounts, activeKanbanBoardId) {
            if (coreAccounts.isNotEmpty() && screen == Screen.Kanban) {
                loadKanbanBoard(refresh = false)
            }
        }
    }
}
