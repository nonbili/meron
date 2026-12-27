package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.size
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CopyThreadParams
import jp.nonbili.meron.shared.FolderCreateParams
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.MoveRssFeedParams
import jp.nonbili.meron.shared.MoveThreadParams
import jp.nonbili.meron.shared.SyncMailParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.threadIdIsAllFeeds
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private fun List<FolderSummary>.hasOnlyBootstrapInbox(): Boolean = size == 1 && first().name.equals(INBOX_FOLDER, ignoreCase = true)

internal fun MeronMobileState.spamFolderForThread(thread: ThreadSummary): String? {
    if (threadIdIsRss(thread.id) || thread.folderRole == "drafts") return null
    val folders = foldersByAccount[thread.accountId].orEmpty()
    val junk = folders.firstOrNull { it.specialUse == "junk" }?.name ?: unifiedAccountFolder(folders, "junk")
    return junk?.takeUnless { kanbanFolderIdsEqual(it, thread.folder) }
}

internal fun MeronMobileState.markThreadAsSpam(
    thread: ThreadSummary,
    onMoved: () -> Unit = {},
) {
    val folder = spamFolderForThread(thread) ?: return
    moveThreadToFolder(thread, folder) {
        refreshKanbanColumnsForAccount(thread.accountId)
        onMoved()
    }
}

// These moves remove rows on success. A read while the move was pending may
// already have hidden the source row, so a failure needs a fresh cache read.
private fun MeronMobileState.reloadFailedMoveSource(thread: ThreadSummary) {
    if (selectedCoreAccountId == thread.accountId || isMergedAccount(selectedCoreAccountId)) {
        syncCoreThreads(syncFirst = false)
    }
    refreshKanbanColumnsForAccount(thread.accountId)
}

internal fun MeronMobileState.ensureThreadActionFolders(
    thread: ThreadSummary,
    includeAllMailAccounts: Boolean,
    onReady: () -> Unit,
) {
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssMoveBetweenAccounts")
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val accounts =
        if (includeAllMailAccounts) {
            coreAccounts.filterNot { accountSummaryIsRss(it) }
        } else {
            coreAccounts.filter { it.id == thread.accountId && !accountSummaryIsRss(it) }
        }
    if (accounts.isEmpty()) {
        status = trs("mobile.status.noMailFolders")
        return
    }
    status = trs("folders.loading")
    scope.launch {
        val folderReadVersion = folderReadGuard.version
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                accounts.associate { account ->
                    var folders = loadAccountFolders(client, account)
                    if (folders.hasOnlyBootstrapInbox()) {
                        withManagedGoogleAuth(client, account.id) {
                            client.sync(
                                SyncMailParams(
                                    accountId = account.id,
                                    folderId = INBOX_FOLDER,
                                    limit = 1,
                                    folders = true,
                                    deferTail = true,
                                ),
                            )
                        }
                        folders = loadAccountFolders(client, account)
                    }
                    account.id to folders
                }
            }
        }.onSuccess { loadedFolders ->
            foldersByAccount = foldersByAccount + loadedFolders.mapValues { (_, folders) -> reconcileFolderUnread(folders, folderReadVersion) }
            status = trs("mobile.status.foldersLoaded")
            onReady()
        }.onFailure {
            status = trsError("mobile.status.loadFoldersFailed", it)
        }
    }
}

/** Shows the folder picker for [thread], swiped in the mail list. Nothing is
 *  asked once the user has gone on to something else while the folders loaded:
 *  another swipe, a selection, another mailbox or screen. */
internal fun MeronMobileState.askWhereToMoveSwipedThread(thread: ThreadSummary) {
    val request = ++swipeMoveRequest
    val accountId = selectedCoreAccountId
    val folderId = selectedCoreFolder
    ensureThreadActionFolders(thread, includeAllMailAccounts = true) {
        val stillThere = screen == Screen.Mail && selectedCoreAccountId == accountId && selectedCoreFolder == folderId
        if (request == swipeMoveRequest && stillThere && selectedMailThreadIds.isEmpty()) {
            selectedMailMoveThreads = listOf(thread)
        }
    }
}

internal fun MeronMobileState.moveThreadToFolder(
    thread: ThreadSummary,
    targetFolderId: String,
    targetAccountId: String = thread.accountId,
    onMoved: () -> Unit = {},
) {
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssMoveBetweenAccounts")
        return
    }
    if (targetAccountId == thread.accountId && kanbanFolderIdsEqual(targetFolderId, thread.folder)) {
        status = trs("mobile.status.alreadyInFolder", mapOf("folder" to targetFolderId.replaceFirstChar { it.uppercase() }))
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val threadsBefore = coreThreads
    val kanbanBefore = kanbanColumns
    val selectedBefore = selectedCoreThread
    val messagesBefore = messages
    val removal = suppressRemovedThread(thread.id)
    // Remove the row optimistically, but keep an open conversation selected
    // until the move succeeds. Clearing it here makes the thread-route fallback
    // pop immediately, then the success callback pops the origin route too.
    coreThreads = coreThreads.filterNot { it.id == thread.id }
    kanbanColumns =
        kanbanColumns.mapValues { (_, state) ->
            state.copy(threads = state.threads.filterNot { it.id == thread.id })
        }
    status = trs("mobile.status.moving")
    scope.launch {
        runCatching {
            requireTransferAffected(
                requireCoreOk(
                    withContext(ioDispatcher) {
                        MobileMailCommandClient(core).move(
                            MoveThreadParams(threadId = thread.id, targetFolderId = targetFolderId, targetAccountId = targetAccountId),
                        )
                    },
                ),
                "moved",
            )
        }.onSuccess { response ->
            removal.complete()
            releaseMovedThread(response)
            applyCoreFolderUnreadChanges(response)
            if (selectedCoreThread?.id == thread.id) {
                selectedCoreThread = null
                messages = emptyList()
            }
            status = trs("mobile.status.moveComplete")
            rememberThreadTransfer(RecentThreadTransfer("move", thread.accountId, targetAccountId, targetFolderId))
            refreshKanbanColumnsForMailEvent(targetAccountId, targetFolderId)
            onMoved()
        }.onFailure {
            removal.rollback()
            Log.w("Mail", "move thread failed", it)
            coreThreads = removal.filter(threadsBefore)
            kanbanColumns = kanbanBefore.mapValues { (_, state) -> state.copy(threads = removal.filter(state.threads)) }
            selectedCoreThread = selectedBefore
            messages = messagesBefore
            showTransferFailure("mail.toast.moveFailed", it)
        }
    }
}

internal fun MeronMobileState.copyThreadToFolder(
    thread: ThreadSummary,
    target: FolderSummary,
) {
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssCannotCopyToMail")
        return
    }
    val targetAccountId = target.accountId.ifBlank { thread.accountId }
    val targetAccount = coreAccounts.firstOrNull { it.id == targetAccountId }
    if (targetAccount == null || accountSummaryIsRss(targetAccount)) {
        status = trs("mobile.status.chooseMailFolder")
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    status = trs("mobile.status.copying")
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                requireTransferAffected(
                    requireCoreOk(
                        MobileMailCommandClient(core).copy(
                            CopyThreadParams(
                                threadId = thread.id,
                                targetAccountId = targetAccountId,
                                targetFolderId = target.name,
                            ),
                        ),
                    ),
                    "copied",
                )
            }
        }.onSuccess {
            rememberThreadTransfer(RecentThreadTransfer("copy", thread.accountId, targetAccountId, target.name))
            status = trs("mobile.status.copyComplete")
            refreshKanbanColumnsForMailEvent(targetAccountId, target.name, refresh = true)
        }.onFailure {
            showTransferFailure("mail.toast.copyFailed", it)
        }
    }
}

/**
 * Move selected threads one at a time, as desktop's bulk move does. All rows
 * leave the lists at once; if one move fails, the threads not yet moved come
 * back. A null [targetAccountId] keeps each thread in its own account.
 */
internal fun MeronMobileState.moveThreadsToFolder(
    threads: List<ThreadSummary>,
    targetFolderId: String,
    targetAccountId: String? = null,
    onMoved: () -> Unit = {},
) {
    threads.singleOrNull()?.let { thread ->
        moveThreadToFolder(thread, targetFolderId, targetAccountId ?: thread.accountId, onMoved)
        return
    }
    if (threads.any { threadIdIsRss(it.id) }) {
        status = trs("mobile.status.rssMoveBetweenAccounts")
        return
    }
    val targets =
        threads.distinctBy { it.id }.filterNot { thread ->
            (targetAccountId ?: thread.accountId) == thread.accountId && kanbanFolderIdsEqual(targetFolderId, thread.folder)
        }
    if (targets.isEmpty()) {
        status = trs("mobile.status.alreadyInFolder", mapOf("folder" to targetFolderId.replaceFirstChar { it.uppercase() }))
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val removals = targets.map { suppressRemovedThread(it.id) }
    val targetIds = targets.map { it.id }.toSet()
    coreThreads = coreThreads.filterNot { it.id in targetIds }
    kanbanColumns =
        kanbanColumns.mapValues { (_, state) ->
            state.copy(threads = state.threads.filterNot { it.id in targetIds })
        }
    status = trs("mobile.status.moving")

    fun reloadMoveTargets(moved: List<ThreadSummary>) {
        moved
            .map { thread -> targetAccountId ?: thread.accountId }
            .distinct()
            .forEach { accountId -> refreshKanbanColumnsForMailEvent(accountId, targetFolderId) }
    }
    scope.launch {
        var completed = 0
        runCatching {
            val client = MobileMailCommandClient(core)
            for ((index, thread) in targets.withIndex()) {
                val accountId = targetAccountId ?: thread.accountId
                val response =
                    requireTransferAffected(
                        requireCoreOk(
                            withContext(ioDispatcher) {
                                client.move(MoveThreadParams(threadId = thread.id, targetFolderId = targetFolderId, targetAccountId = accountId))
                            },
                        ),
                        "moved",
                    )
                removals[index].complete()
                completed++
                releaseMovedThread(response)
                applyCoreFolderUnreadChanges(response)
                if (selectedCoreThread?.id == thread.id) {
                    selectedCoreThread = null
                    messages = emptyList()
                }
                rememberThreadTransfer(RecentThreadTransfer("move", thread.accountId, accountId, targetFolderId))
            }
        }.onSuccess {
            status = trs("mail.toast.movedCount", mapOf("count" to targets.size))
            reloadMoveTargets(targets)
            onMoved()
        }.onFailure {
            // The ones moved before the failure stay moved: show them where they went.
            reloadMoveTargets(targets.take(completed))
            removals.drop(completed).forEach { removal -> removal.rollback() }
            targets.distinctBy { thread -> thread.accountId }.forEach { thread -> reloadFailedMoveSource(thread) }
            showTransferFailure("mail.toast.moveFailed", it, completed, targets.size)
        }
    }
}

/** Copy selected threads one at a time, stopping at the first failure. */
internal fun MeronMobileState.copyThreadsToFolder(
    threads: List<ThreadSummary>,
    target: FolderSummary,
) {
    threads.singleOrNull()?.let { thread ->
        copyThreadToFolder(thread, target)
        return
    }
    if (threads.any { threadIdIsRss(it.id) }) {
        status = trs("mobile.status.rssCannotCopyToMail")
        return
    }
    val targets = threads.distinctBy { it.id }
    if (targets.isEmpty()) return
    val targetAccountId = target.accountId.ifBlank { targets.first().accountId }
    val targetAccount = coreAccounts.firstOrNull { it.id == targetAccountId }
    if (targetAccount == null || accountSummaryIsRss(targetAccount)) {
        status = trs("mobile.status.chooseMailFolder")
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    status = trs("mobile.status.copying")
    scope.launch {
        var completed = 0
        runCatching {
            val client = MobileMailCommandClient(core)
            for (thread in targets) {
                withContext(ioDispatcher) {
                    requireTransferAffected(
                        requireCoreOk(
                            client.copy(
                                CopyThreadParams(threadId = thread.id, targetAccountId = targetAccountId, targetFolderId = target.name),
                            ),
                        ),
                        "copied",
                    )
                }
                completed++
                rememberThreadTransfer(RecentThreadTransfer("copy", thread.accountId, targetAccountId, target.name))
            }
        }.onSuccess {
            status = trs("mail.toast.copiedCount", mapOf("count" to targets.size))
            refreshKanbanColumnsForMailEvent(targetAccountId, target.name, refresh = true)
        }.onFailure {
            if (completed > 0) refreshKanbanColumnsForMailEvent(targetAccountId, target.name, refresh = true)
            showTransferFailure("mail.toast.copyFailed", it, completed, targets.size)
        }
    }
}

internal fun MeronMobileState.createFolderAndMoveThread(
    thread: ThreadSummary,
    name: String,
    onMoved: () -> Unit = {},
) {
    val trimmed = name.trim()
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssMoveBetweenAccounts")
        return
    }
    if (trimmed.isBlank()) {
        status = trs("folders.nameRequired")
        return
    }
    val account = coreAccounts.firstOrNull { it.id == thread.accountId }
    if (account == null) {
        status = trs("mobile.status.accountNotFound")
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    status = trs("mobile.status.creatingFolder")
    val removal = suppressRemovedThread(thread.id)
    scope.launch {
        val folderReadVersion = folderReadGuard.version
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                withManagedGoogleAuth(client, thread.accountId) {
                    client.createFolder(FolderCreateParams(accountId = thread.accountId, name = trimmed))
                }
                val folders = loadAccountFolders(client, account)
                val createdFolder = folders.folderCreatedAs(trimmed)
                val created = createdFolder?.name ?: trimmed
                if (created.equals(thread.folder, ignoreCase = true)) {
                    throw IllegalStateException(trs("mobile.status.alreadyInFolder", mapOf("folder" to (createdFolder?.displayName ?: trimmed))))
                }
                val response =
                    withManagedGoogleAuth(client, thread.accountId) {
                        requireTransferAffected(requireCoreOk(client.move(MoveThreadParams(threadId = thread.id, targetFolderId = created))), "moved")
                    }
                folders to response
            }
        }.onSuccess { (folders, response) ->
            removal.complete()
            releaseMovedThread(response)
            foldersByAccount = foldersByAccount + (account.id to reconcileFolderUnread(folders, folderReadVersion))
            val destination = folders.folderCreatedAs(trimmed)?.name ?: trimmed
            rememberThreadTransfer(RecentThreadTransfer("move", thread.accountId, thread.accountId, destination))
            removeThreadEverywhere(thread.id)
            if (selectedCoreThread?.id == thread.id) {
                selectedCoreThread = null
                messages = emptyList()
            }
            status = trs("mobile.status.folderCreatedAndMoved")
            onMoved()
        }.onFailure {
            removal.rollback()
            reloadFailedMoveSource(thread)
            showTransferFailure("mobile.status.createFolderFailed", it)
        }
    }
}

internal sealed interface KanbanColumnMoveResolution {
    data object Noop : KanbanColumnMoveResolution

    data class Blocked(
        val reasonKey: String,
    ) : KanbanColumnMoveResolution

    /** Tag columns are states rather than places: the mail stays where it is. */
    data class Tag(
        val add: String?,
        val remove: String?,
    ) : KanbanColumnMoveResolution

    /** A feed to [targetAccountId], filed in [targetFolder] there (blank: none). */
    data class MoveRss(
        val originAccountId: String,
        val targetAccountId: String,
        val targetFolder: String = "",
    ) : KanbanColumnMoveResolution

    data class MoveMail(
        val originAccountId: String,
        val originFolderId: String,
        val targetAccountId: String,
        val targetFolderId: String,
        /** The tag of the tag column the card left, taken off as it moves. */
        val removeTag: String? = null,
    ) : KanbanColumnMoveResolution
}

/**
 * Decide what dropping [thread] from [source] onto [target] does, as desktop's
 * resolveKanbanMove does. A card can live in a folder other than the column
 * showing it (unified views, or all-folders / tag searches), so the card's own
 * account and folder are always the real origin; dropping onto its own folder
 * is a no-op. Dropping on a tag column tags the thread and takes off the tag of
 * the tag column it came from.
 */
internal fun resolveKanbanColumnMove(
    thread: ThreadSummary,
    source: KanbanColumnSpec?,
    target: KanbanColumnSpec,
    accounts: List<AccountSummary>,
): KanbanColumnMoveResolution {
    if (isChatSource(target.accountId)) return KanbanColumnMoveResolution.Blocked("kanban.drop.chatTarget")
    val sourceTag = source?.let(::kanbanColumnTag)
    val targetTag = kanbanColumnTag(target)
    if (targetTag != null) {
        if (targetTag == sourceTag) return KanbanColumnMoveResolution.Noop
        if (threadIdIsRss(thread.id)) return KanbanColumnMoveResolution.Blocked("kanban.drop.feedToMail")
        // A column that would never list it: another account's, a unified one
        // this account stays out of, or any of them for mail thrown away, which
        // tag searches skip.
        val discarded = thread.folderRole == "trash" || thread.folderRole == "junk"
        val listed =
            if (target.accountId == UNIFIED_ACCOUNT_ID) {
                accounts.firstOrNull { it.id == thread.accountId }?.includedInUnified != false
            } else {
                target.accountId == thread.accountId
            }
        if (!listed || discarded) return KanbanColumnMoveResolution.Blocked("kanban.drop.savedSearchTarget")
        return KanbanColumnMoveResolution.Tag(add = targetTag, remove = sourceTag)
    }
    if (target.accountId == UNIFIED_ACCOUNT_ID) {
        return KanbanColumnMoveResolution.Blocked("mobile.status.moveToFolderColumn")
    }
    // A saved search only lists matches; a card dropped on it might not be one.
    if (target.query.isNotBlank()) return KanbanColumnMoveResolution.Blocked("kanban.drop.savedSearchTarget")
    val targetAccount =
        accounts.firstOrNull { it.id == target.accountId }
            ?: return KanbanColumnMoveResolution.Blocked("mobile.status.targetAccountNotFound")
    if (threadIdIsRss(thread.id)) {
        // An RSS account's "All" card is no feed to move.
        if (threadIdIsAllFeeds(thread.id)) return KanbanColumnMoveResolution.Noop
        if (!accountSummaryIsRss(targetAccount)) {
            return KanbanColumnMoveResolution.Blocked("mobile.status.rssOnlyToRssAccounts")
        }
        // Onto a folder's column, the feed is filed in that folder; onto the
        // Inbox's, in none. The Inbox lists filed feeds too, so a card dropped
        // back on the column it came from stays where it is filed.
        val sameColumn = source != null && kanbanColumnKey(source) == kanbanColumnKey(target)
        if (sameColumn || (thread.accountId == target.accountId && kanbanFolderIdsEqual(thread.folder, target.folderId))) {
            return KanbanColumnMoveResolution.Noop
        }
        return KanbanColumnMoveResolution.MoveRss(
            originAccountId = thread.accountId,
            targetAccountId = target.accountId,
            targetFolder = target.folderId.takeUnless { it.equals(INBOX_FOLDER, ignoreCase = true) }.orEmpty(),
        )
    }
    if (accountSummaryIsRss(targetAccount)) {
        return KanbanColumnMoveResolution.Blocked("mobile.status.mailCannotMoveToFeeds")
    }
    if (thread.accountId == target.accountId && kanbanFolderIdsEqual(thread.folder, target.folderId)) {
        // Out of a tag column onto its own folder: leaving the column is all that's left.
        return if (sourceTag != null) KanbanColumnMoveResolution.Tag(add = null, remove = sourceTag) else KanbanColumnMoveResolution.Noop
    }
    return KanbanColumnMoveResolution.MoveMail(
        originAccountId = thread.accountId,
        originFolderId = thread.folder,
        targetAccountId = target.accountId,
        targetFolderId = target.folderId,
        removeTag = sourceTag,
    )
}

internal fun MeronMobileState.moveThreadToColumn(
    thread: ThreadSummary,
    source: KanbanColumnSpec?,
    target: KanbanColumnSpec,
    /** Handed the ids of the cards the drop took care of. */
    onMoved: (Set<String>) -> Unit = {},
) {
    val move = resolveKanbanColumnMove(thread, source, target, coreAccounts)
    if (move == KanbanColumnMoveResolution.Noop) return
    if (move is KanbanColumnMoveResolution.Blocked) {
        status = trs(move.reasonKey)
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (move is KanbanColumnMoveResolution.Tag) {
        scope.launch {
            runCatching {
                applyKanbanColumnMove(thread, move)
            }.onSuccess {
                if (move.add != null) status = trs("tags.added", mapOf("tag" to move.add))
                onMoved(setOf(thread.id))
            }.onFailure {
                showTransferFailure("kanban.move.failed", it)
            }
        }
        return
    }
    val removal = suppressRemovedThread(thread.id)
    status = trs("mobile.status.moving")
    scope.launch {
        runCatching {
            applyKanbanColumnMove(thread, move)
        }.onSuccess { response ->
            finishKanbanColumnMove(thread, move, removal, response.orEmpty())
            loadKanbanColumn(target, refresh = false)
            status = trs("mobile.status.moveComplete")
            onMoved(setOf(thread.id))
        }.onFailure {
            removal.rollback()
            reloadFailedMoveSource(thread)
            showTransferFailure("mail.toast.moveFailed", it)
        }
    }
}

/**
 * Drop several cards of [source] onto [target] at once, one at a time as
 * [moveThreadsToFolder] does. Each card resolves on its own, so a drop that
 * suits only some of them moves those and reports the rest; the first failure
 * stops it, and the cards not yet moved come back. [onMoved] is handed the
 * ids of the cards it took care of, which on a failure may be only some.
 */
internal fun MeronMobileState.moveThreadsToColumn(
    threads: List<ThreadSummary>,
    source: KanbanColumnSpec?,
    target: KanbanColumnSpec,
    onMoved: (Set<String>) -> Unit = {},
) {
    val unique = threads.distinctBy { it.id }
    unique.singleOrNull()?.let { thread ->
        moveThreadToColumn(thread, source, target, onMoved)
        return
    }
    val resolved =
        unique
            .map { thread -> thread to resolveKanbanColumnMove(thread, source, target, coreAccounts) }
            .filterNot { (_, move) -> move == KanbanColumnMoveResolution.Noop }
    val blocked = resolved.mapNotNull { (_, move) -> move as? KanbanColumnMoveResolution.Blocked }
    val moves = resolved.filterNot { (_, move) -> move is KanbanColumnMoveResolution.Blocked }
    if (moves.isEmpty()) {
        blocked.firstOrNull()?.let { status = trs(it.reasonKey) }
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // A tag leaves the mail where it is; everything else leaves the lists at
    // once, as a bulk move does, so a second drop can't pick the cards up again
    // while this one works through them. A failure reloads them back.
    val removals = moves.map { (thread, move) -> if (move is KanbanColumnMoveResolution.Tag) null else suppressRemovedThread(thread.id) }
    val leaving = moves.filterNot { (_, move) -> move is KanbanColumnMoveResolution.Tag }.map { (thread, _) -> thread.id }.toSet()
    coreThreads = coreThreads.filterNot { it.id in leaving }
    kanbanColumns =
        kanbanColumns.mapValues { (_, state) ->
            state.copy(threads = state.threads.filterNot { it.id in leaving })
        }
    status = trs("mobile.status.moving")
    scope.launch {
        var completed = 0
        runCatching {
            for ((index, entry) in moves.withIndex()) {
                val (thread, move) = entry
                val response = applyKanbanColumnMove(thread, move)
                removals[index]?.let { removal -> finishKanbanColumnMove(thread, move, removal, response.orEmpty()) }
                completed++
            }
        }.onSuccess {
            loadKanbanColumn(target, refresh = false)
            val tagged = moves.map { (_, move) -> move }.filterIsInstance<KanbanColumnMoveResolution.Tag>()
            val addedTag = tagged.firstNotNullOfOrNull { it.add }
            val moved =
                if (tagged.size == moves.size && addedTag != null) {
                    trs("tags.added", mapOf("tag" to addedTag))
                } else {
                    trs("mail.toast.movedCount", mapOf("count" to moves.size))
                }
            status =
                if (blocked.isEmpty()) {
                    moved
                } else {
                    "$moved · ${trs("kanban.drop.skipped", mapOf("count" to blocked.size))}"
                }
            onMoved(moves.map { (thread, _) -> thread.id }.toSet())
        }.onFailure {
            if (completed > 0) {
                loadKanbanColumn(target, refresh = false)
                onMoved(moves.take(completed).map { (thread, _) -> thread.id }.toSet())
            }
            removals.drop(completed).forEach { removal -> removal?.rollback() }
            moves
                .drop(completed)
                .map { (thread, _) -> thread }
                .distinctBy { it.accountId }
                .forEach { thread -> reloadFailedMoveSource(thread) }
            showTransferFailure("mail.toast.moveFailed", it, completed, moves.size)
        }
    }
}

/**
 * Carry out one card's [move], returning the core's answer for a move and null
 * for a tag. A move that fails puts back the tag it took off, so a failed drop
 * changes nothing.
 */
private suspend fun MeronMobileState.applyKanbanColumnMove(
    thread: ThreadSummary,
    move: KanbanColumnMoveResolution,
): String? =
    when (move) {
        is KanbanColumnMoveResolution.Tag -> {
            setThreadTags(thread, add = listOfNotNull(move.add), remove = listOfNotNull(move.remove))
            null
        }

        is KanbanColumnMoveResolution.MoveRss -> {
            // Filed in the column's folder, in its own account or the one it
            // moves to, in one write.
            withContext(ioDispatcher) {
                requireCoreOk(
                    MobileMailCommandClient(core).moveRssFeed(
                        MoveRssFeedParams(threadId = thread.id, targetAccountId = move.targetAccountId, folder = move.targetFolder),
                    ),
                )
            }
        }

        is KanbanColumnMoveResolution.MoveMail -> {
            // First, while the thread id still names it: the move gives it a new one.
            if (move.removeTag != null) setThreadTags(thread, remove = listOf(move.removeTag))
            try {
                withContext(ioDispatcher) {
                    requireTransferAffected(
                        requireCoreOk(
                            MobileMailCommandClient(core).move(
                                MoveThreadParams(
                                    threadId = thread.id,
                                    targetFolderId = move.targetFolderId,
                                    targetAccountId = move.targetAccountId,
                                ),
                            ),
                        ),
                        "moved",
                    )
                }
            } catch (error: Throwable) {
                if (move.removeTag != null) runCatching { setThreadTags(thread, add = listOf(move.removeTag)) }
                throw error
            }
        }

        KanbanColumnMoveResolution.Noop, is KanbanColumnMoveResolution.Blocked -> {
            error("unreachable")
        }
    }

/** Take a card that [applyKanbanColumnMove] moved out of every list. */
private fun MeronMobileState.finishKanbanColumnMove(
    thread: ThreadSummary,
    move: KanbanColumnMoveResolution,
    removal: ThreadRemoval,
    response: String,
) {
    if (move is KanbanColumnMoveResolution.MoveMail) {
        rememberThreadTransfer(
            RecentThreadTransfer("move", move.originAccountId, move.targetAccountId, move.targetFolderId),
        )
    }
    removal.complete()
    releaseMovedThread(response)
    applyCoreFolderUnreadChanges(response)
    removeThreadEverywhere(thread.id)
    // A feed's card is in its account's Inbox as well as its folder's: those
    // lists, and both accounts' folders, are read again.
    if (move is KanbanColumnMoveResolution.MoveRss) {
        refreshFeedCards(thread.id, move.originAccountId)
        if (move.targetAccountId != move.originAccountId) refreshFeedCards(thread.id, move.targetAccountId)
        scope.launch {
            refreshFolderCountsFor(move.originAccountId)
            if (move.targetAccountId != move.originAccountId) refreshFolderCountsFor(move.targetAccountId)
        }
    }
}
