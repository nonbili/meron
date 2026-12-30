package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MarkAllReadParams
import jp.nonbili.meron.shared.MarkReadParams
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.RssMarkReadParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.mailThreadIdFolder
import jp.nonbili.meron.shared.parseFolderUnreadChanges
import jp.nonbili.meron.shared.requireCoreAllOk
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.threadIdIsAllFeeds
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

// The drawer's unread badges read the folder caches, not the list rows, so
// clearing rows optimistically on its own left them showing the pre-mark totals
// until the write answered. These apply the same change to the caches up front;
// the response — and the sync that follows — still replace them with the
// server's own numbers.
private fun MeronMobileState.cachedFolderUnread(
    accountId: String,
    folderId: String,
): Int = folderUnread(foldersByAccount[accountId] ?: coreFolders.filter { it.accountId == accountId }, folderId)

private fun MeronMobileState.applyLocalFolderUnread(counts: Map<Pair<String, String>, Int>) {
    if (counts.isEmpty()) return
    val patch = { folder: FolderSummary ->
        counts.entries
            .firstOrNull { (target, _) ->
                target.first == folder.accountId && folder.name.equals(target.second, ignoreCase = folder.role == INBOX_FOLDER)
            }?.let { folder.copy(unread = it.value) } ?: folder
    }
    foldersByAccount = foldersByAccount.mapValues { (_, folders) -> folders.map(patch) }
    coreFolders = coreFolders.map(patch)
}

// Folder totals after marking [mailFolders] read folder-wide and taking the
// [rssRows] marked here off their own folders, paired with the totals they had.
private fun MeronMobileState.plannedFolderUnread(
    mailFolders: List<Pair<String, String>>,
    rssRows: List<ThreadSummary>,
): Pair<Map<Pair<String, String>, Int>, Map<Pair<String, String>, Int>> {
    val next = mutableMapOf<Pair<String, String>, Int>()
    val before = mutableMapOf<Pair<String, String>, Int>()
    mailFolders.forEach { target ->
        before[target] = cachedFolderUnread(target.first, target.second)
        next[target] = 0
    }
    rssRows.forEach { row ->
        val target = row.accountId to row.folder
        if (target.first.isBlank() || target.second.isBlank()) return@forEach
        before.getOrPut(target) { cachedFolderUnread(target.first, target.second) }
        next[target] = (next[target] ?: before.getValue(target)) - 1
    }
    return next.mapValues { (_, value) -> value.coerceAtLeast(0) } to before
}

internal fun MeronMobileState.toggleRead(thread: ThreadSummary) {
    val backendThreadId = thread.backendThreadId()
    val isRssThread = threadIdIsRss(backendThreadId)
    val itemIds = listOf(thread.id).takeIf { backendThreadId != thread.id }.orEmpty()
    runCoreThreadAction(
        thread = thread,
        label = if (thread.unread) "Mark read" else "Mark unread",
        doneStatus = trs(if (thread.unread) "mail.toast.markedReadCount" else "mail.toast.markedUnreadCount", mapOf("count" to 1)),
        failedStatus = trs(if (thread.unread) "notification.markReadFailed" else "mobile.status.markUnreadFailed"),
        action = {
            readMarkMutex.withLock {
                if (isRssThread) {
                    markRssRead(RssMarkReadParams(threadId = backendThreadId, seen = thread.unread, itemKeys = thread.rssItemKeys()))
                } else {
                    markRead(MarkReadParams(threadId = backendThreadId, seen = thread.unread, messageIds = itemIds))
                }
            }
        },
        // Marking unread flags the newest message only (see the core), so the
        // card comes back as a single unread message rather than claiming every
        // message in the thread is unread.
        update = { threads ->
            threads.map {
                if (it.id == thread.id) {
                    it.copy(unread = !thread.unread, unreadCount = if (thread.unread) 0 else 1)
                } else {
                    it
                }
            }
        },
        afterSuccess = { refreshFeedCards(backendThreadId, thread.accountId) },
    )
}

// The mails that reading unread `messages` reads, by folder: each message, or
// with unread reactions shown on it, what the core says is unread behind it.
private fun unreadMailsByFolder(messages: List<MessageBody>): Map<String, List<String>> =
    messages
        .flatMap { message ->
            message.unreadMails.map { it.folderId to it.id }.ifEmpty { listOf(message.folderId to message.id) }
        }.groupBy({ it.first }, { it.second })

// How many more unread mails reading `messages` takes off the thread's card
// than the messages themselves, which readLedger accounts for.
private fun MeronMobileState.reactionsOnCard(
    thread: ThreadSummary,
    messages: List<MessageBody>,
): Int =
    unreadMailsByFolder(messages).entries.sumOf { (folder, ids) -> if (cardCountsFolder(thread, folder)) ids.size else 0 } -
        messages.count { cardCountsFolder(thread, it.folderId) }

internal fun MeronMobileState.toggleMessageRead(message: MessageBody) {
    val thread = selectedCoreThread ?: return
    val backendThreadId = thread.backendThreadId()
    val seen = message.unread
    val mailsByFolder =
        if (seen) unreadMailsByFolder(listOf(message)) else mapOf(message.folderId to listOf(message.id))
    val reactions = if (seen) reactionsOnCard(thread, listOf(message)) else 0
    // Marked unread by hand, it is unread itself, and its reactions stay read.
    if (!seen) updateMessageEverywhere(message.id) { it.copy(unreadMails = emptyList()) }
    val (op, changes) = readLedger.begin(listOf(Triple(message.id, message.folderId, message.unread)), unread = !seen)
    applyReadChanges(thread, changes, extraCardDelta = -reactions)
    status = trs(if (seen) "mobile.status.markingRead" else "mobile.status.markingUnread")
    scope.launch {
        readMarkMutex.withLock {
            runCatching {
                requireCoreOk(
                    withContext(ioDispatcher) {
                        val client = MobileMailCommandClient(core)
                        // Feed items carry "<thread>#<item key>" ids the core splits
                        // apart, so one item reads back the same way a message does.
                        if (threadIdIsRss(backendThreadId)) {
                            client.markRssRead(
                                RssMarkReadParams(threadId = backendThreadId, seen = seen, itemKeys = listOf(message.id)),
                            )
                        } else {
                            mailsByFolder
                                .map { (folder, ids) ->
                                    requireCoreOk(
                                        withManagedGoogleAuth(client, thread.accountId) {
                                            client.markRead(
                                                MarkReadParams(
                                                    threadId = backendThreadId,
                                                    seen = seen,
                                                    messageIds = ids,
                                                    folderId = folder,
                                                ),
                                            )
                                        },
                                    )
                                }.last()
                        }
                    },
                )
            }.onSuccess {
                applyReadChanges(thread, readLedger.finish(op, succeeded = true))
                refreshFeedCards(backendThreadId, thread.accountId)
                status = trs(if (seen) "mail.toast.markedReadCount" else "mail.toast.markedUnreadCount", mapOf("count" to 1))
            }.onFailure {
                applyReadChanges(thread, readLedger.finish(op, succeeded = false), extraCardDelta = reactions)
                Log.w("Mail", "toggle message read failed", it)
                status = trsError("mobile.status.messageUpdateFailed", it)
            }
        }
    }
}

// Scroll-driven read marking, like desktop: local state flips optimistically
// and settles through readLedger, so a failed folder turns its messages unread
// again unless a later write still pending covers them. ThreadUi then holds a
// turned-back message like a hand-unread one until it leaves the viewport, so
// reading it again retries instead of looping on a dead connection. For RSS the
// message ids ("<thread>#<item key>") pass through as item keys; the core
// strips the thread prefix.
internal fun MeronMobileState.markMessagesReadOnScroll(messageIds: List<String>) {
    val thread = selectedCoreThread ?: return
    val backendThreadId = thread.backendThreadId()
    val ids = messageIds.distinct().filter { id -> messages.any { it.id == id && it.unread } }
    if (ids.isEmpty()) return
    // Group by folder here, not inside the coroutine: a thread can span folders
    // and `messages` may be replaced (thread switch, page reload, a rollback from
    // a concurrent action) before the IO block runs, which would silently drop
    // the mark instead of sending it.
    val idsByFolder = messages.filter { it.id in ids }.groupBy { it.folderId }
    // One op per folder: each folder's request succeeds or fails on its own.
    val ops =
        idsByFolder.mapValues { (_, folderMessages) ->
            val (op, changes) = readLedger.begin(folderMessages.map { Triple(it.id, it.folderId, it.unread) }, unread = false)
            applyReadChanges(thread, changes, extraCardDelta = -reactionsOnCard(thread, folderMessages))
            op
        }
    scope.launch {
        readMarkMutex.withLock {
            // One response per folder, each carrying only that folder's unread counts.
            val responses = mutableListOf<String>()
            val failedFolders = mutableSetOf<String>()
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                if (threadIdIsRss(backendThreadId)) {
                    runCatching {
                        requireCoreOk(client.markRssRead(RssMarkReadParams(threadId = backendThreadId, seen = true, itemKeys = ids)))
                    }.onSuccess { responses += it }
                        .onFailure {
                            Log.w("Mail", "scroll mark read failed", it)
                            failedFolders += idsByFolder.keys
                        }
                } else {
                    idsByFolder.forEach { (folder, folderMessages) ->
                        // Reactions shown on these messages may be in other folders.
                        unreadMailsByFolder(folderMessages).forEach { (mailFolder, mailIds) ->
                            runCatching {
                                requireCoreOk(
                                    withManagedGoogleAuth(client, thread.accountId) {
                                        client.markRead(
                                            MarkReadParams(
                                                threadId = backendThreadId,
                                                seen = true,
                                                messageIds = mailIds,
                                                folderId = mailFolder,
                                            ),
                                        )
                                    },
                                )
                            }.onSuccess { responses += it }
                                .onFailure {
                                    Log.w("Mail", "scroll mark read failed", it)
                                    failedFolders += folder
                                }
                        }
                    }
                }
            }
            // Apply whatever came back, so a later folder failing does not discard the
            // unread counts of the folders that succeeded.
            responses.forEach(::applyCoreFolderUnreadChanges)
            ops.forEach { (folder, op) ->
                val failed = folder in failedFolders
                val reactions = if (failed) reactionsOnCard(thread, idsByFolder.getValue(folder)) else 0
                applyReadChanges(thread, readLedger.finish(op, succeeded = !failed), extraCardDelta = reactions)
            }
            if (responses.isNotEmpty()) refreshFeedCards(backendThreadId, thread.accountId)
        }
    }
}

// The conversation was viewed to the bottom: mark the whole thread read, which
// also covers unread messages on older pages that were never loaded. The core
// marks every message it still has unread, so the op covers every loaded
// message — including one whose own per-message mark is pending and may fail,
// which this request then reads anyway. Unread on unloaded pages exists only in
// the card's count; that share comes off optimistically and goes back on
// failure.
internal fun MeronMobileState.markThreadReadOnScroll() {
    val thread = selectedCoreThread ?: return
    val backendThreadId = thread.backendThreadId()
    // An RSS account's "All" thread spans every feed: reaching its end marks only
    // the items read on the way, never the whole account's.
    if (threadIdIsAllFeeds(backendThreadId)) return
    if (!thread.unread && messages.none { it.unread }) return
    val (op, changes) = readLedger.begin(messages.map { Triple(it.id, it.folderId, it.unread) }, unread = false)
    val loadedOnCard = changes.count { it.moved && cardCountsFolder(thread, it.folder) }
    val cardUnread = if (thread.unread) thread.unreadCount.coerceAtLeast(1) else 0
    val unloadedOnCard = (cardUnread - loadedOnCard).coerceAtLeast(0)
    applyReadChanges(thread, changes, extraCardDelta = -unloadedOnCard)
    scope.launch {
        readMarkMutex.withLock {
            runCatching {
                requireCoreOk(
                    withContext(ioDispatcher) {
                        val client = MobileMailCommandClient(core)
                        if (threadIdIsRss(backendThreadId)) {
                            client.markRssRead(RssMarkReadParams(threadId = backendThreadId, seen = true))
                        } else {
                            withManagedGoogleAuth(client, thread.accountId) {
                                client.markRead(MarkReadParams(threadId = backendThreadId, seen = true))
                            }
                        }
                    },
                )
            }.onSuccess { response ->
                applyCoreFolderUnreadChanges(response)
                applyReadChanges(thread, readLedger.finish(op, succeeded = true))
                refreshFeedCards(backendThreadId, thread.accountId)
            }.onFailure {
                Log.w("Mail", "thread mark read failed", it)
                applyReadChanges(thread, readLedger.finish(op, succeeded = false), extraCardDelta = unloadedOnCard)
            }
        }
    }
}

// Show read-state changes from readLedger. The loaded messages take the
// reported state outright — they may have been replaced by a reload since the
// ledger last spoke — while the card's count moves only by what the ledger saw
// change, in the card's own mailbox (plus `extraCardDelta`, for unread the card
// counts on pages that are not loaded). Relative, not a snapshot, so unread
// that arrived meanwhile stays counted.
private fun MeronMobileState.applyReadChanges(
    thread: ThreadSummary,
    changes: List<MessageReadLedger.Change>,
    extraCardDelta: Int = 0,
) {
    val shown = changes.associate { it.id to it.unread }
    if (messages.any { message -> shown[message.id]?.let { it != message.unread } == true }) {
        messages = messages.map { message -> shown[message.id]?.let { message.copy(unread = it) } ?: message }
    }
    val delta =
        changes.filter { it.moved && cardCountsFolder(thread, it.folder) }.sumOf { if (it.unread) 1 else -1 } + extraCardDelta
    if (delta == 0) return
    currentThreadSummary(thread.id)?.let { current -> updateThreadEverywhere(current) { threadWithUnreadDelta(it, delta) } }
}

// Whether a message in `folder` counts toward the thread card's unread count.
// That count is mailbox-scoped, so reading a Sent reply must not clear the
// INBOX card's remaining unread state. The card's folder comes from the thread
// id, since `thread.folder` holds the Kanban column id when the thread was
// opened from a column: a role for the unified columns, no mailbox at all for
// starred.
private fun MeronMobileState.cardCountsFolder(
    thread: ThreadSummary,
    folder: String,
): Boolean {
    val cardFolder = mailThreadIdFolder(thread.backendThreadId()).ifBlank { thread.folder }
    return threadCardCoversFolder(cardFolder, foldersByAccount[thread.accountId].orEmpty(), folder)
}

// The live copy of a thread card, which may have moved on since an action
// captured it: the open thread, the list, or a Kanban column.
private fun MeronMobileState.currentThreadSummary(threadId: String): ThreadSummary? =
    selectedCoreThread?.takeIf { it.id == threadId }
        ?: coreThreads.firstOrNull { it.id == threadId }
        ?: kanbanColumns.values.firstNotNullOfOrNull { state -> state.threads.firstOrNull { it.id == threadId } }

internal fun MeronMobileState.markVisibleMailboxAllRead() {
    val viewFolders = viewFoldersOf(selectedCoreAccountId).map { it.accountId to it.folderId }
    val inFolders = { row: ThreadSummary, folders: List<Pair<String, String>> ->
        folders.any { (accountId, folderId) -> row.accountId == accountId && kanbanFolderIdsEqual(folderId, row.folder) }
    }
    // A search in a view lists mail from outside its folders, which stays unread.
    val unread = coreThreads.filter { it.unread && (!isViewAccount(selectedCoreAccountId) || inFolders(it, viewFolders)) }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val accountsById = coreAccounts.associateBy { it.id }
    val unifiedStarred = selectedCoreAccountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(selectedCoreFolder)
    // A saved search lists only part of its folders: never marked folder-wide.
    val savedSearch = customViewFor(selectedCoreAccountId)?.isSavedSearch == true
    // Only its own rows: an edited one keeps the last list's up until its
    // search answers.
    if (savedSearch &&
        visibleMailboxKey !=
        mailboxCacheKey(selectedCoreAccountId, selectedCoreFolder, mailSearch, mailFilter, mailAttachmentsOnly, mailSearchScope)
    ) {
        status = trs("mobile.status.noUnreadMessages")
        return
    }
    // Starred rows are single items spread across folders, so there is no
    // mailbox to mark: read them item by item, the way their column does. So
    // are a saved search's matches.
    val starredTargets =
        if (unifiedStarred || savedSearch) {
            unread
                .filterNot { threadIdIsRss(it.id) }
                .groupBy { it.backendThreadId() }
                .map { (threadId, rows) ->
                    // A starred card is one message; a saved search's card is the
                    // whole thread (its id is the thread's), which the core marks
                    // only when no message ids narrow it, as on a board.
                    threadId to if (rows.any { it.id == threadId }) emptyList() else rows.map { it.id }
                }
        } else {
            emptyList()
        }
    val unifiedRole = unifiedFolderRole(selectedCoreFolder)
    val unifiedMailAccounts =
        if (selectedCoreAccountId == UNIFIED_ACCOUNT_ID && !unifiedStarred) {
            coreAccounts.filter { it.includedInUnified && !accountSummaryIsRss(it) }
        } else {
            emptyList()
        }
    // The unified view marks the selected role (Sent, Archive, ...) in each
    // account; the core resolves the mailbox itself, and the resolved names
    // here only steer the optimistic badges and rows.
    val mailTargets =
        if (unifiedStarred || savedSearch) {
            emptyList()
        } else if (selectedCoreAccountId == UNIFIED_ACCOUNT_ID) {
            unifiedMailAccounts.mapNotNull { account ->
                val folders = foldersByAccount[account.id] ?: coreFolders.filter { it.accountId == account.id }
                unifiedAccountFolder(folders, unifiedRole)?.let { account.id to it }
            }
        } else if (isViewAccount(selectedCoreAccountId)) {
            viewFolders
        } else {
            val account = accountsById[selectedCoreAccountId]
            if (account != null && !accountSummaryIsRss(account)) listOf(selectedCoreAccountId to selectedCoreFolder) else emptyList()
        }
    val rssTargets = unread.filter { threadIdIsRss(it.backendThreadId()) }
    if (mailTargets.isEmpty() && unifiedMailAccounts.isEmpty() && starredTargets.isEmpty() && rssTargets.isEmpty()) {
        status = trs("mobile.status.noUnreadMessages")
        return
    }
    val viewAccount = selectedCoreAccountId
    val threadsBefore = coreThreads
    val kanbanBefore = kanbanColumns
    val foldersBefore = foldersByAccount
    val coreFoldersBefore = coreFolders
    // Only cards this mark covers: the loaded rows, and anything else in a
    // mailbox marked folder-wide. Other columns keep their unread state.
    val clearedIds = unread.map { it.id }.toSet()
    val inMarkedFolder = { card: ThreadSummary -> inFolders(card, mailTargets) }
    coreThreads = coreThreads.map { if (it.id in clearedIds) it.copy(unread = false) else it }
    kanbanColumns =
        kanbanColumns.mapValues { (_, state) ->
            state.copy(
                threads =
                    state.threads.map {
                        if (it.unread && (it.id in clearedIds || inMarkedFolder(it))) it.copy(unread = false) else it
                    },
            )
        }
    applyLocalFolderUnread(plannedFolderUnread(mailTargets, rssTargets).first)
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                val responses = mutableListOf<String>()
                starredTargets.forEach { (threadId, messageIds) ->
                    responses += requireCoreOk(client.markRead(MarkReadParams(threadId = threadId, messageIds = messageIds)))
                }
                if (unifiedMailAccounts.isNotEmpty()) {
                    unifiedMailAccounts.forEach { withManagedGoogleAuth(client, it.id) { "" } }
                    responses +=
                        requireCoreAllOk(
                            client.markAllRead(MarkAllReadParams(accountId = UNIFIED_ACCOUNT_ID, folderId = unifiedRole)),
                        )
                } else if (viewFolders.isNotEmpty() && !savedSearch) {
                    viewFolders.map { it.first }.distinct().forEach { withManagedGoogleAuth(client, it) { "" } }
                    responses += requireCoreAllOk(client.markAllRead(MarkAllReadParams(accountId = viewAccount, folderId = INBOX_FOLDER)))
                } else {
                    mailTargets.forEach { (accountId, folderId) ->
                        responses +=
                            requireCoreOk(
                                withManagedGoogleAuth(client, accountId) {
                                    client.markAllRead(MarkAllReadParams(accountId = accountId, folderId = folderId))
                                },
                            )
                    }
                }
                rssTargets.groupBy { it.backendThreadId() }.forEach { (threadId, rows) ->
                    requireCoreOk(
                        client.markRssRead(
                            RssMarkReadParams(
                                threadId = threadId,
                                seen = true,
                                itemKeys = rows.flatMap { it.rssItemKeys() }.distinct(),
                            ),
                        ),
                    )
                }
                responses
            }
        }.onSuccess { responses ->
            responses.forEach(::applyCoreFolderUnreadChanges)
            status = trs("mobile.ios.markedUnreadItemCountRead", mapOf("count" to unread.size))
            syncCoreThreads(syncFirst = false)
        }.onFailure {
            Log.w("Mail", "mark all read failed", it)
            coreThreads = threadsBefore
            kanbanColumns = kanbanBefore
            foldersByAccount = foldersBefore
            coreFolders = coreFoldersBefore
            val failed = trsError("mobile.status.markAllReadFailed", it)
            status = failed
            // Some of a view's folders can be marked all the same: show
            // what the store has for each.
            if (isViewAccount(viewAccount)) syncCoreThreads(syncFirst = false, successStatus = failed)
        }
    }
}

private fun MeronMobileState.markKanbanCardsReadElsewhere(
    key: String,
    readIds: Set<String>,
) {
    kanbanColumns =
        kanbanColumns.mapValues { (otherKey, state) ->
            val cleared = state.threads.filter { it.unread && it.id in readIds }
            if (otherKey == key || cleared.isEmpty()) {
                state
            } else {
                state.copy(
                    threads = state.threads.map { if (it.id in readIds) it.copy(unread = false) else it },
                    unreadCount = state.unreadCount?.let { count -> (count - cleared.sumOf { it.unreadCount.coerceAtLeast(1) }).coerceAtLeast(0) },
                )
            }
        }
}

internal fun MeronMobileState.markKanbanColumnAllRead(column: KanbanColumnSpec) {
    markKanbanColumnsAllRead(listOf(column))
}

internal fun MeronMobileState.markKanbanBoardAllRead() {
    val board = kanbanBoards.firstOrNull { it.id == activeKanbanBoardId } ?: return
    // Chats are read by opening them.
    markKanbanColumnsAllRead(board.columns.filterNot { isChatSource(it.accountId) }.distinctBy(::kanbanColumnKey))
}

private fun MeronMobileState.markKanbanColumnsAllRead(columns: List<KanbanColumnSpec>) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (kanbanMarkingRead || columns.isEmpty()) return
    kanbanMarkingRead = true
    val accounts = coreAccounts
    // Capture every column's targets up front, then clear them all optimistically
    // so the board flips at once. A failed column puts back only its own rows and
    // badge; other columns are never rolled back.
    val plans =
        columns.map { column ->
            val key = kanbanColumnKey(column)
            val state = kanbanColumns[key]
            val unread = state?.threads.orEmpty().filter { it.unread }
            // A saved search marks only its matches read, never the whole folder,
            // so it goes thread by thread like the starred aggregate.
            val perItem = isUnifiedStarredColumn(column) || column.query.isNotBlank()
            val mailAccounts =
                if (perItem) {
                    emptyList()
                } else if (column.accountId == UNIFIED_ACCOUNT_ID) {
                    accounts.filter { it.includedInUnified && !accountSummaryIsRss(it) }
                } else {
                    accounts.filter { it.id == column.accountId && !accountSummaryIsRss(it) }
                }
            val writes =
                mailAccounts.isNotEmpty() ||
                    (perItem && unread.any { !threadIdIsRss(it.id) }) ||
                    unread.any { threadIdIsRss(it.backendThreadId()) }
            val mailFolders =
                mailAccounts.mapNotNull { account ->
                    val folderId =
                        if (column.accountId == UNIFIED_ACCOUNT_ID) {
                            unifiedAccountFolder(foldersByAccount[account.id].orEmpty(), column.folderId)
                        } else {
                            column.folderId
                        }
                    folderId?.let { account.id to it }
                }
            val (folderUnreadNext, folderUnreadBefore) =
                plannedFolderUnread(mailFolders, unread.filter { threadIdIsRss(it.backendThreadId()) })
            KanbanMarkReadPlan(
                column,
                key,
                unread,
                perItem,
                mailAccounts,
                writes,
                state?.unreadCount,
                folderUnreadNext,
                folderUnreadBefore,
            )
        }
    val folderTargets = plans.flatMap { it.folderUnread.keys }.toSet()
    for (plan in plans) {
        val readIds = plan.unread.map { it.id }.toSet()
        updateKanbanColumn(plan.key) { state ->
            state.copy(
                threads = state.threads.map { if (it.id in readIds) it.copy(unread = false) else it },
                unreadCount = if (plan.writes) 0 else state.unreadCount,
            )
        }
        applyLocalFolderUnread(plan.folderUnread)
    }
    val optimisticIds = plans.flatMap { plan -> plan.unread.map { it.id } }.toSet()
    val coreUnreadBefore = coreThreads.filter { it.id in optimisticIds }.associate { it.id to it.unread }
    coreThreads = coreThreads.map { if (it.id in optimisticIds) it.copy(unread = false) else it }
    scope.launch(start = kotlinx.coroutines.CoroutineStart.UNDISPATCHED) {
        folderReadGuard.begin(folderTargets)
        val boardReadVersion = folderReadGuard.version
        val confirmedFolders = mutableMapOf<Pair<String, String>, Int>()
        val succeededIds = mutableSetOf<String>()
        val failedIds = mutableSetOf<String>()
        try {
            val requests = KanbanReadRequests()
            val writeVersions = mutableMapOf<String, Long>()
            var failures = 0
            val marked = mutableSetOf<Pair<String, String>>()
            for (plan in plans) {
                val column = plan.column
                val key = plan.key
                val unread = plan.unread
                val perItem = plan.perItem
                val mailAccounts = plan.mailAccounts
                val unifiedTarget =
                    if (column.accountId != UNIFIED_ACCOUNT_ID && mailAccounts.any { it.includedInUnified }) {
                        // A saved unified search marks only its matches, so it never stands in.
                        columns.firstOrNull {
                            it.accountId == UNIFIED_ACCOUNT_ID && !isUnifiedStarredColumn(it) && it.query.isBlank() &&
                                unifiedColumnMatchesFolder(it.folderId, foldersByAccount[column.accountId].orEmpty(), column.folderId)
                        }
                    } else {
                        null
                    }
                val writeColumn = unifiedTarget ?: column
                val writeVersion = writeVersions.getOrPut(kanbanColumnKey(writeColumn)) { folderReadGuard.version }
                val result =
                    runCatching {
                        withContext(ioDispatcher) {
                            val client = MobileMailCommandClient(core)
                            val responses = mutableListOf<String>()
                            if (mailAccounts.isNotEmpty()) {
                                responses +=
                                    requests.run("folder:${kanbanColumnKey(writeColumn)}") {
                                        val params = MarkAllReadParams(accountId = writeColumn.accountId, folderId = writeColumn.folderId)
                                        val response =
                                            if (writeColumn.accountId == UNIFIED_ACCOUNT_ID) {
                                                accounts
                                                    .filter { it.includedInUnified && !accountSummaryIsRss(it) }
                                                    .forEach { withManagedGoogleAuth(client, it.id) { "" } }
                                                client.markAllRead(params)
                                            } else {
                                                withManagedGoogleAuth(client, writeColumn.accountId) {
                                                    client.markAllRead(params)
                                                }
                                            }
                                        requireCoreAllOk(response)
                                    }
                            }
                            if (perItem) {
                                unread.filterNot { threadIdIsRss(it.id) }.groupBy { it.backendThreadId() }.forEach { (threadId, rows) ->
                                    // A starred card is one message; a saved search's card is the
                                    // whole thread (its id is the thread's), which the core marks
                                    // only when no message ids narrow it, as in toggleRead.
                                    val messageIds =
                                        if (rows.any { it.id == threadId }) emptyList() else rows.map { it.id }.distinct().sorted()
                                    responses +=
                                        requests.run("thread:$threadId:$messageIds") {
                                            withManagedGoogleAuth(client, rows.first().accountId) {
                                                requireCoreOk(client.markRead(MarkReadParams(threadId = threadId, messageIds = messageIds)))
                                            }
                                        }
                                }
                            }
                            unread.filter { threadIdIsRss(it.backendThreadId()) }.groupBy { it.backendThreadId() }.forEach { (threadId, rows) ->
                                val itemKeys = rows.flatMap { it.rssItemKeys() }.distinct().sorted()
                                responses +=
                                    requests.run("rss:$threadId:$itemKeys") {
                                        requireCoreOk(client.markRssRead(RssMarkReadParams(threadId = threadId, seen = true, itemKeys = itemKeys)))
                                    }
                            }
                            responses
                        }
                    }
                result
                    .onSuccess { responses ->
                        // Reapply: a column reload that raced the write may have put
                        // the pre-write rows and badge back over the optimistic clear.
                        val readIds = unread.map { it.id }.toSet()
                        updateKanbanColumn(key) { state ->
                            state.copy(
                                threads = state.threads.map { if (it.id in readIds) it.copy(unread = false) else it },
                                unreadCount = if (plan.writes) 0 else state.unreadCount,
                            )
                        }
                        coreThreads = coreThreads.map { if (it.id in readIds) it.copy(unread = false) else it }
                        // A thread-by-thread write raises no folder change for the
                        // board to reload on, so other columns holding the same
                        // cards (the folder's own, another saved search) follow here.
                        if (plan.perItem) markKanbanCardsReadElsewhere(key, readIds)
                        responses.forEach { applyCoreFolderUnreadChangesAt(it, writeVersion) }
                        val changes = responses.flatMap(::parseFolderUnreadChanges)
                        for ((target, count) in plan.folderUnread) {
                            confirmedFolders[folderReadTarget(target.first, target.second)] = changes
                                .lastOrNull {
                                    it.accountId == target.first && it.folderId.equals(target.second, ignoreCase = target.second.equals(INBOX_FOLDER, true))
                                }?.unread ?: count
                        }
                        applyLocalFolderUnread(
                            plan.folderUnread.mapValues { (target, _) ->
                                folderReadGuard.resolveMutation(target.first, target.second, confirmedFolders.getValue(folderReadTarget(target.first, target.second)), writeVersion)
                            },
                        )
                        succeededIds += readIds
                        marked += unread.map { it.accountId to it.backendThreadId() }
                        // A feed item read here also counts on its feed's and its
                        // account's "All" card, which other columns may show.
                        unread
                            .filter { threadIdIsRss(it.backendThreadId()) }
                            .distinctBy { it.accountId }
                            .forEach { refreshFeedCards(it.backendThreadId(), it.accountId) }
                    }.onFailure {
                        if (it is kotlinx.coroutines.CancellationException) throw it
                        Log.w("Mail", "kanban mark all read failed", it)
                        failures++
                        val readIds = unread.map { it.id }.toSet()
                        failedIds += readIds
                        updateKanbanColumn(key) { state ->
                            state.copy(
                                threads = state.threads.map { if (it.id in readIds) it.copy(unread = true) else it },
                                unreadCount = if (plan.writes) plan.unreadCountBefore else state.unreadCount,
                            )
                        }
                        applyLocalFolderUnread(
                            plan.folderUnreadBefore.mapValues { (target, previous) ->
                                folderReadGuard.resolveMutation(target.first, target.second, confirmedFolders[folderReadTarget(target.first, target.second)] ?: previous, boardReadVersion)
                            },
                        )
                    }
            }
            // A row shared with a column that did succeed is read on the server.
            val revertIds = failedIds - succeededIds
            if (revertIds.isNotEmpty()) {
                coreThreads = coreThreads.map { thread -> coreUnreadBefore[thread.id]?.takeIf { thread.id in revertIds }?.let { thread.copy(unread = it) } ?: thread }
            }
            val language = textLanguageTag
            status =
                if (failures > 0) {
                    localizedString(language, "notification.markReadFailed")
                } else {
                    localizedString(language, "mail.toast.markedReadCount", mapOf("count" to marked.size))
                }
        } finally {
            folderReadGuard.end(folderTargets)
            kanbanMarkingRead = false
        }
    }
}
