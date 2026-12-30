package jp.nonbili.meron.ui

import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarResult
import androidx.compose.ui.input.key.key
import jp.nonbili.meron.shared.MarkStarredParams
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.MoveThreadParams
import jp.nonbili.meron.shared.RemoveRssFeedParams
import jp.nonbili.meron.shared.RssMarkStarredParams
import jp.nonbili.meron.shared.ThreadActionParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.parseFolderUnreadChanges
import jp.nonbili.meron.shared.parseThreadActionLocationResponse
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.threadIdIsAllFeeds
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun MeronMobileState.runCoreThreadAction(
    thread: ThreadSummary,
    /** For the log only. */
    label: String,
    /** Shown once the action is done, unless the undo snackbar is. */
    doneStatus: String?,
    /** Shown, with the reason, if the action fails. */
    failedStatus: String,
    action: suspend MobileMailCommandClient.() -> String,
    update: (List<ThreadSummary>) -> List<ThreadSummary>,
    undoMessage: String? = null,
    onUndo: ((String) -> Unit)? = null,
    afterSuccess: (() -> Unit)? = null,
    removesThread: Boolean = false,
    /** Reads the core's reply once the action is done, before [afterSuccess]. */
    onResponse: ((String) -> Unit)? = null,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // Apply optimistically so the UI reacts instantly, then revert if the core
    // call fails. Snapshots taken here back the failure rollback.
    val threadsBefore = coreThreads
    val kanbanBefore = kanbanColumns
    val removal = if (removesThread) suppressRemovedThread(thread.id) else null
    coreThreads = update(coreThreads).forStarredView(selectedCoreAccountId, selectedCoreFolder)
    kanbanColumns =
        kanbanColumns.mapValues { (key, state) ->
            val (accountId, folderId) = kanbanKeyAccountFolder(key)
            val nextThreads = update(state.threads).forStarredView(accountId, folderId)
            val unreadDelta = loadedUnreadCount(nextThreads) - loadedUnreadCount(state.threads)
            state.copy(
                threads = nextThreads,
                unreadCount = state.unreadCount?.let { (it + unreadDelta).coerceAtLeast(0) },
            )
        }
    // The action commits immediately; Undo issues a compensating action (onUndo).
    // Track the commit so an Undo tap waits for it to finish, and is skipped if
    // the commit itself failed (the UI has already rolled back in that case).
    val committed = CompletableDeferred<String?>()
    scope.launch {
        runCatching {
            requireCoreOk(
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    withManagedGoogleAuth(client, thread.accountId) { client.action() }
                },
            )
        }.onSuccess { response ->
            removal?.complete()
            if (removesThread) releaseMovedThread(response)
            applyCoreFolderUnreadChanges(response)
            if ((undoMessage == null || onUndo == null) && doneStatus != null) status = doneStatus
            committed.complete(response)
            onResponse?.invoke(response)
            afterSuccess?.invoke()
        }.onFailure {
            removal?.rollback()
            Log.w("Mail", "$label failed", it)
            coreThreads = removal?.filter?.invoke(threadsBefore) ?: threadsBefore
            kanbanColumns = kanbanBefore.mapValues { (_, state) -> state.copy(threads = removal?.filter?.invoke(state.threads) ?: state.threads) }
            status = withReason(failedStatus, it.message) { key, args -> trs(key, args) }
            snackbarHost.currentSnackbarData?.dismiss()
            committed.complete(null)
        }
    }
    // Show the undo snackbar immediately rather than gating it on the round-trip,
    // so the undo window starts the moment the user sees the optimistic change.
    if (undoMessage != null && onUndo != null) {
        scope.launch {
            val result =
                snackbarHost.showSnackbar(
                    message = undoMessage,
                    actionLabel = trs("buttons.undo"),
                    duration = SnackbarDuration.Long,
                )
            if (result == SnackbarResult.ActionPerformed) {
                snackbarHost.currentSnackbarData?.dismiss()
                committed.await()?.let { response -> onUndo(response) }
            }
        }
    }
}

internal fun MeronMobileState.applyCoreFolderUnreadChanges(response: String) {
    applyCoreFolderUnreadChangesAt(response, null)
}

internal fun MeronMobileState.applyCoreFolderUnreadChangesAt(
    response: String,
    started: Long?,
) {
    val changes =
        parseFolderUnreadChanges(response).map { change ->
            change.copy(unread = folderReadGuard.recordMutation(change.accountId, change.folderId, change.unread, started))
        }
    if (changes.isEmpty()) return
    val nextByAccount = foldersByAccount.toMutableMap()
    changes.groupBy { it.accountId }.forEach { (accountId, accountChanges) ->
        val counts = accountChanges.associateBy { it.folderId }
        nextByAccount[accountId] =
            nextByAccount[accountId].orEmpty().map { folder ->
                counts.entries
                    .firstOrNull { (folderId, _) -> folder.name.equals(folderId, ignoreCase = folder.role == "inbox") }
                    ?.value
                    ?.let { folder.copy(unread = it.unread) } ?: folder
            }
    }
    val nextCoreFolders =
        coreFolders.map { folder ->
            changes
                .firstOrNull {
                    it.accountId == folder.accountId && folder.name.equals(it.folderId, ignoreCase = folder.role == "inbox")
                }?.let { folder.copy(unread = it.unread) } ?: folder
        }
    coreFolders = nextCoreFolders
    foldersByAccount = nextByAccount
}

// Moves a thread back to the folder it was in before an archive/delete and
// restores the pre-action list snapshots, backing the "Undo" snackbar action.
internal fun MeronMobileState.restoreThread(
    thread: ThreadSummary,
    threadsSnapshot: List<ThreadSummary>,
    kanbanSnapshot: Map<String, KanbanColumnState>,
    actionResponse: String,
) {
    if (!coreLoaded) return
    val undoThreadId =
        undoSourceThreadId(thread, actionResponse)
            ?: run {
                status = trs("mobile.status.undoUnavailable")
                return
            }
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                requireCoreOk(
                    MobileMailCommandClient(core).move(
                        MoveThreadParams(threadId = undoThreadId, targetFolderId = thread.folder),
                    ),
                )
            }
        }.onSuccess {
            threadRemovalGuard.release(thread.id)
            coreThreads = threadsSnapshot
            kanbanColumns = kanbanSnapshot
            status = trs("mobile.status.restored")
        }.onFailure {
            status = trsError("mobile.status.undoFailed", it)
        }
    }
}

private fun undoSourceThreadId(
    thread: ThreadSummary,
    actionResponse: String,
): String? {
    val location = parseThreadActionLocationResponse(actionResponse)
    if (location.permanent) return null
    if (location.threadId.isNotBlank()) return location.threadId
    if (location.folder.isBlank()) return thread.id
    val threadKey = thread.id.substringAfterLast("#", missingDelimiterValue = "")
    if (thread.accountId.isBlank() || threadKey.isBlank()) return thread.id
    return "${thread.accountId}#${location.folder}#$threadKey"
}

private fun MeronMobileState.refreshUnifiedStarredAfterFlagChange() {
    mailboxCache = mailboxCache.filterKeys { it.accountId != UNIFIED_ACCOUNT_ID || !isUnifiedStarredFolder(it.folderId) }
    if (selectedCoreAccountId != UNIFIED_ACCOUNT_ID || !isUnifiedStarredFolder(selectedCoreFolder)) return
    syncCoreThreads(syncFirst = false)
}

internal fun MeronMobileState.toggleStar(thread: ThreadSummary) {
    val backendThreadId = thread.backendThreadId()
    // Starring every item of every feed at once is not offered (the core refuses it).
    if (threadIdIsAllFeeds(backendThreadId)) return
    val isRssThread = threadIdIsRss(backendThreadId)
    val itemIds = listOf(thread.id).takeIf { backendThreadId != thread.id }.orEmpty()
    runCoreThreadAction(
        thread = thread,
        label = if (thread.starred) "Unstar" else "Star",
        doneStatus = trs(if (thread.starred) "mobile.status.starRemoved" else "mobile.status.starAdded"),
        failedStatus = trs(if (thread.starred) "mobile.status.unstarFailed" else "mobile.status.starFailed"),
        action = {
            if (isRssThread) {
                markRssStarred(
                    RssMarkStarredParams(
                        threadId = backendThreadId,
                        starred = !thread.starred,
                        itemKeys = thread.rssItemKeys(),
                    ),
                )
            } else {
                markStarred(MarkStarredParams(threadId = backendThreadId, starred = !thread.starred, messageIds = itemIds))
            }
        },
        update = { threads -> threads.map { if (it.id == thread.id) it.copy(starred = !thread.starred) else it } },
        afterSuccess = {
            refreshUnifiedStarredAfterFlagChange()
            refreshFeedCards(backendThreadId, thread.accountId)
        },
    )
}

/** Stop [thread]'s new mail from notifying, or let it again. */
internal fun MeronMobileState.toggleMute(thread: ThreadSummary) {
    val muted = !thread.muted
    scope.launch {
        runCatching {
            requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).setThreadMuted(thread.backendThreadId(), muted) })
        }.onSuccess {
            updateThreadEverywhere(selectedCoreThread?.takeIf { it.id == thread.id } ?: thread) { it.copy(muted = muted) }
        }.onFailure {
            status = it.message.orEmpty().ifBlank { trs(if (muted) "chats.mute" else "chats.unmute") }
        }
    }
}

internal fun MeronMobileState.updateMessageEverywhere(
    messageId: String,
    update: (MessageBody) -> MessageBody,
) {
    messages = messages.map { if (it.id == messageId) update(it) else it }
}

// The live copy of a thread card, which may have moved on since an action
// captured it: the open thread, the list, or a Kanban column.
internal fun MeronMobileState.currentThreadSummary(threadId: String): ThreadSummary? =
    selectedCoreThread?.takeIf { it.id == threadId }
        ?: coreThreads.firstOrNull { it.id == threadId }
        ?: kanbanColumns.values.firstNotNullOfOrNull { state -> state.threads.firstOrNull { it.id == threadId } }

internal fun MeronMobileState.toggleMessageStarred(message: MessageBody) {
    val thread = selectedCoreThread ?: return
    val backendThreadId = thread.backendThreadId()
    val starred = !message.starred
    val messagesBefore = messages
    val threadsBefore = coreThreads
    val kanbanBefore = kanbanColumns
    val selectedBefore = selectedCoreThread
    updateMessageEverywhere(message.id) { it.copy(starred = starred) }
    updateThreadEverywhere(thread) { it.copy(starred = messages.any { message -> message.starred }) }
    status = if (starred) "Starring..." else "Unstarring..."
    scope.launch {
        runCatching {
            requireCoreOk(
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    if (threadIdIsRss(backendThreadId)) {
                        client.markRssStarred(
                            RssMarkStarredParams(threadId = backendThreadId, starred = starred, itemKeys = listOf(message.id)),
                        )
                    } else {
                        withManagedGoogleAuth(client, thread.accountId) {
                            client.markStarred(
                                MarkStarredParams(
                                    threadId = backendThreadId,
                                    starred = starred,
                                    messageIds = listOf(message.id),
                                    folderId = message.folderId,
                                ),
                            )
                        }
                    }
                },
            )
        }.onSuccess {
            refreshUnifiedStarredAfterFlagChange()
            refreshFeedCards(backendThreadId, thread.accountId)
            status = trs(if (starred) "mobile.status.starAdded" else "mobile.status.starRemoved")
        }.onFailure {
            messages = messagesBefore
            coreThreads = threadsBefore
            kanbanColumns = kanbanBefore
            selectedCoreThread = selectedBefore
            status = trsError(if (starred) "mobile.status.starFailed" else "mobile.status.unstarFailed", it)
        }
    }
}

internal fun MeronMobileState.deleteMessage(
    message: MessageBody,
    /** Leaves the thread view when this was its last message (#180): with
     * nothing left to show it would spin on an empty thread. */
    onThreadEmptied: () -> Unit = {},
) {
    val thread = selectedCoreThread ?: return
    // A thread can span folders (e.g. an INBOX message and its replies in Sent),
    // so delete from the message's own folder, not the thread's nominal folder.
    val messageFolder = message.folderId.ifBlank { thread.folder }
    val messagesBefore = messages
    messages = messages.filterNot { it.id == message.id }
    // No older page left to load either: the conversation is gone, and its
    // card leaves the list now, through the removal guard like a thread delete,
    // so it can't be reopened onto the old message while a slow server works.
    // Only a message from the card's own folder takes the card along: a Sent
    // copy deleted here leaves the Inbox copy, and its card, in place.
    val emptied = messages.isEmpty() && messageCursor.isBlank()
    val threadsBefore = coreThreads
    val kanbanBefore = kanbanColumns
    val cardRemoval =
        if (emptied && messageFolder == thread.folder) {
            suppressRemovedThread(thread.id).also {
                coreThreads = coreThreads.filterNot { it.id == thread.id }
                kanbanColumns = kanbanColumns.mapValues { (_, column) -> column.copy(threads = column.threads.filterNot { it.id == thread.id }) }
            }
        } else {
            null
        }
    // Deleting the thread's last draft has to take its "Draft" marker down too.
    // The marker is UI-side state the core's next thread list would rewrite, but
    // returning to the list reloads nothing, so leaving it set keeps the badge
    // on a row whose draft is gone. Another draft still here keeps it on.
    // The reply bar's own saved draft lives on the server without a row in
    // messages until a later read brings one back, so the visible rows alone do
    // not say whether this was the thread's last draft.
    val barHoldsADraftHere =
        quickReplyDraftSaved && quickReplyDraftId.isNotBlank() && quickReplyThreadId == thread.backendThreadId()
    val clearedDraftThreadId =
        thread
            .backendThreadId()
            .takeIf {
                folderIsDrafts(messageFolder) &&
                    !barHoldsADraftHere &&
                    messages.none { other -> folderIsDrafts(other.folderId) }
            }
    clearedDraftThreadId?.let { clearThreadDraftEverywhere(it) }
    status = trs("mobile.status.deletingMessage")
    if (emptied) onThreadEmptied()
    scope.launch {
        runCatching {
            val response =
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    withManagedGoogleAuth(client, thread.accountId) {
                        client.delete(
                            ThreadActionParams(
                                threadId = thread.id,
                                folderId = messageFolder,
                                messageIds = listOf(message.id),
                            ),
                        )
                    }
                }
            requireCoreOk(response)
        }.onSuccess {
            cardRemoval?.complete()
            status = trs("mobile.status.deleteComplete")
        }.onFailure {
            Log.w("Mail", "delete message failed", it)
            // Put the bubble back only while its thread is still the one open:
            // an emptied thread was left at once, and another may be showing.
            if (selectedCoreThread?.id == thread.id) messages = messagesBefore
            cardRemoval?.let { removal ->
                removal.rollback()
                coreThreads = removal.filter(threadsBefore)
                kanbanColumns = kanbanBefore.mapValues { (_, column) -> column.copy(threads = removal.filter(column.threads)) }
            }
            clearedDraftThreadId?.let { threadId -> markThreadDraftEverywhere(threadId) }
            status = trsError("mail.toast.deleteFailed", it)
        }
    }
}

internal fun MeronMobileState.archiveOrRemove(thread: ThreadSummary) {
    if (threadIdIsRss(thread.id)) {
        // The "All" card is no feed to remove.
        if (threadIdIsAllFeeds(thread.id)) return
        if (thread.rssItemKeys().isNotEmpty()) {
            status = trs("mobile.status.rssItemsCannotBeRemoved")
            return
        }
        runCoreThreadAction(
            thread = thread,
            label = "Remove feed",
            doneStatus = trs("feeds.toast.feedRemoved"),
            failedStatus = trs("feeds.toast.failedToRemove"),
            removesThread = true,
            action = { removeRssFeed(RemoveRssFeedParams(threadId = thread.id)) },
            update = { threads -> threads.filterNot { it.id == thread.id } },
            afterSuccess = {
                syncCoreThreads(
                    accountOverride = thread.accountId,
                    folderOverride = INBOX_FOLDER,
                    syncFirst = false,
                    successStatus = trs("feeds.toast.feedRemoved"),
                )
            },
        )
    } else if (thread.folderRole == "archive") {
        archiveInPlace(thread)
    } else {
        val threadsSnapshot = coreThreads
        val kanbanSnapshot = kanbanColumns
        runCoreThreadAction(
            thread = thread,
            label = "Archive",
            doneStatus = null,
            failedStatus = trs("mail.toast.archiveFailed"),
            removesThread = true,
            action = { archive(ThreadActionParams(threadId = thread.id)) },
            update = { threads -> threads.filterNot { it.id == thread.id } },
            undoMessage = trs("mail.toast.archivedCount", mapOf("count" to 1)),
            onUndo = { response -> restoreThread(thread, threadsSnapshot, kanbanSnapshot, response) },
        )
    }
}

/**
 * Archive a thread viewed in the Archive folder (Gmail's All Mail). The core
 * takes its Inbox copies out of the Inbox (mail_model::archive_plan), and the
 * thread stays listed here, so its card stays too, and there is nothing to
 * undo from this view.
 */
private fun MeronMobileState.archiveInPlace(thread: ThreadSummary) {
    runCoreThreadAction(
        thread = thread,
        label = "Archive",
        doneStatus = null,
        failedStatus = trs("mail.toast.archiveFailed"),
        action = { archive(ThreadActionParams(threadId = thread.id)) },
        update = { threads -> threads },
        onResponse = { response ->
            val location = parseThreadActionLocationResponse(response)
            status =
                if (location.alreadyArchived) {
                    trs("mail.toast.alreadyArchived")
                } else {
                    trs("mail.toast.archivedCount", mapOf("count" to 1))
                }
            if (!location.alreadyArchived) {
                val left = location.threadId.isNotBlank() && location.threadId != thread.id
                if (left) {
                    // A folder that only looks like the Archive folder (a Gmail
                    // label named "Archive"): the thread did leave, so its card goes.
                    removeArchivedCard(thread.id)
                    releaseMovedThread(response)
                } else if (location.sourceFolder.isNotBlank()) {
                    // Archived in place: the conversation left the Inbox, so
                    // its Inbox card (a Kanban column, a cached list) goes.
                    val account = thread.id.substringBefore('#', missingDelimiterValue = "")
                    val key = thread.id.substringAfterLast('#', missingDelimiterValue = "")
                    if (account.isNotBlank() && key.isNotBlank()) {
                        removeArchivedCard("$account#${location.sourceFolder}#$key")
                    }
                }
            }
        },
    )
}

/** Take a card off after the core moved its thread, through the removal
 * guard like any other removal: cached mailboxes drop it, and reads already
 * under way can't bring it back. */
private fun MeronMobileState.removeArchivedCard(threadId: String) {
    val removal = suppressRemovedThread(threadId)
    coreThreads = coreThreads.filterNot { it.id == threadId }
    kanbanColumns = kanbanColumns.mapValues { (_, column) -> column.copy(threads = column.threads.filterNot { it.id == threadId }) }
    removal.complete()
}

internal fun MeronMobileState.deleteThread(thread: ThreadSummary) {
    if (threadIdIsAllFeeds(thread.backendThreadId())) return
    if (threadIdIsRss(thread.backendThreadId())) {
        status = trs(if (thread.rssItemKeys().isNotEmpty()) "mobile.status.rssItemsCannotBeDeleted" else "mobile.status.useRemoveFeed")
        return
    }
    val threadsSnapshot = coreThreads
    val kanbanSnapshot = kanbanColumns
    runCoreThreadAction(
        thread = thread,
        label = "Delete",
        doneStatus = null,
        failedStatus = trs("mail.toast.deleteFailed"),
        removesThread = true,
        action = { delete(ThreadActionParams(threadId = thread.id, folderId = thread.folder)) },
        update = { threads -> threads.filterNot { it.id == thread.id } },
        undoMessage = trs(threadDeletedStatusKey(thread.folderRole), mapOf("count" to 1)),
        onUndo = { response -> restoreThread(thread, threadsSnapshot, kanbanSnapshot, response) },
    )
}
