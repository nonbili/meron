package jp.nonbili.meron.ui

import androidx.compose.foundation.lazy.items
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.MoveRssFeedParams
import jp.nonbili.meron.shared.RenameRssFeedParams
import jp.nonbili.meron.shared.SetRssFeedFolderParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.parseFeedRenameResponse
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.threadIdIsAllFeeds
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// An RSS item counts on two cards: its feed's and its account's "All" card. A
// read or star change made in one is re-read from the store for both, as the
// lists hold no items to count from. Reading the store is cheap: no server.
internal fun MeronMobileState.refreshFeedCards(
    threadId: String,
    accountId: String,
) {
    if (!threadIdIsRss(threadId) || accountId.isBlank()) return
    reloadVisibleMailboxFor(accountId, "")
    refreshKanbanColumnsForAccount(accountId)
    // Starred lists every account's feed items, Unified or not.
    kanbanBoards
        .firstOrNull { it.id == activeKanbanBoardId }
        ?.columns
        ?.filter { it.accountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(it.folderId) }
        ?.distinctBy(::kanbanColumnKey)
        ?.forEach { loadKanbanColumn(it, refresh = false) }
}

/** Names a feed in the list; an empty [name] restores the feed's own title,
 *  which only the core knows, so every cached row (the visible list, Kanban
 *  columns and the open feed) takes the name the core answers with. */
internal fun MeronMobileState.renameFeed(
    thread: ThreadSummary,
    name: String,
) {
    var listed = name
    val feedId = thread.backendThreadId()
    // A starred article shares its feed's thread id but keeps its own subject;
    // only the feed's own row is titled by the feed's name.
    val rename = { threads: List<ThreadSummary> ->
        if (listed.isEmpty()) {
            threads
        } else {
            threads.map {
                when {
                    it.backendThreadId() != feedId -> it
                    it.rssItemKeys().isEmpty() -> it.copy(subject = listed, sender = listed)
                    else -> it.copy(sender = listed)
                }
            }
        }
    }
    runCoreThreadAction(
        thread = thread,
        label = "Rename feed",
        doneStatus = trs("feeds.toast.feedRenamed"),
        failedStatus = trs("feeds.toast.failedToRename"),
        action = {
            renameRssFeed(RenameRssFeedParams(threadId = thread.id, title = name)).also { response ->
                parseFeedRenameResponse(response).takeIf { it.isNotEmpty() }?.let { listed = it }
            }
        },
        update = rename,
        afterSuccess = {
            coreThreads = rename(coreThreads)
            kanbanColumns = kanbanColumns.mapValues { (_, state) -> state.copy(threads = rename(state.threads)) }
            if (listed.isNotEmpty() && selectedCoreThread?.id == thread.id) {
                selectedCoreThread = selectedCoreThread?.copy(subject = listed, sender = listed)
            }
        },
    )
}

/** Files a feed under [folder] of its account; a blank one leaves it in none.
 *  The feed leaves the lists of the folder it was in and joins the new one's. */
internal fun MeronMobileState.setFeedFolder(
    thread: ThreadSummary,
    folder: String,
) {
    val feedId = thread.backendThreadId()
    if (!threadIdIsRss(feedId) || threadIdIsAllFeeds(feedId)) return
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val accountId = thread.accountId
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                requireCoreOk(MobileMailCommandClient(core).setRssFeedFolder(SetRssFeedFolderParams(feedId, folder.trim())))
            }
        }.onSuccess {
            refreshFolderCountsFor(accountId)
            // The open feed now shows, and offers to move from, its new folder.
            val filed = folder.trim().takeUnless { it.isEmpty() || it.equals(INBOX_FOLDER, ignoreCase = true) } ?: INBOX_FOLDER
            selectedCoreThread?.takeIf { it.id == thread.id }?.let { selectedCoreThread = it.copy(folder = filed) }
            // A folder lasts until it is deleted, but a list left showing one
            // gone from the account (deleted on another device) goes back to
            // the Inbox.
            val emptied =
                selectedCoreAccountId == accountId &&
                    !selectedCoreFolder.equals(INBOX_FOLDER, ignoreCase = true) &&
                    foldersByAccount[accountId].orEmpty().none { it.name == selectedCoreFolder }
            if (emptied) openCoreMailbox(accountId, INBOX_FOLDER)
            refreshFeedCards(feedId, accountId)
            status = trs("feeds.toast.folderChanged")
        }.onFailure {
            Log.w("Mail", "set feed folder failed", it)
            status = trsError("feeds.toast.failedToChangeFolder", it)
        }
    }
}

/**
 * Move a feed to [folder] (an id: "inbox" for no folder) of [targetAccountId],
 * like desktop's "Move to". Within its own account it is filed there; into
 * another, the feed takes a new thread id, so [onMovedAway] closes what showed
 * it.
 */
internal fun MeronMobileState.moveFeed(
    thread: ThreadSummary,
    targetAccountId: String,
    folder: String,
    onMovedAway: () -> Unit = {},
) {
    val filed = if (folder.equals(INBOX_FOLDER, ignoreCase = true)) "" else folder
    if (targetAccountId == thread.accountId) {
        setFeedFolder(thread, filed)
        return
    }
    val feedId = thread.backendThreadId()
    if (!threadIdIsRss(feedId) || threadIdIsAllFeeds(feedId)) return
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val sourceAccountId = thread.accountId
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                requireCoreOk(
                    MobileMailCommandClient(core).moveRssFeed(
                        MoveRssFeedParams(threadId = feedId, targetAccountId = targetAccountId, folder = filed),
                    ),
                )
            }
        }.onSuccess {
            refreshFolderCountsFor(sourceAccountId)
            refreshFolderCountsFor(targetAccountId)
            refreshFeedCards(feedId, sourceAccountId)
            refreshFeedCards(feedId, targetAccountId)
            status = trs("feeds.toast.feedMoved")
            onMovedAway()
        }.onFailure {
            Log.w("Mail", "move feed failed", it)
            status = trsError("feeds.toast.failedToMove", it)
        }
    }
}

/** Where [feed] can move: every RSS account (its own first) with its folders,
 *  its Inbox ("All feeds", [feedTitle]) first; none for a
 *  thread that is not a feed of its own. */
internal fun MeronMobileState.feedMoveTargets(
    feed: ThreadSummary?,
    feedTitle: String,
): List<FeedMoveTarget> {
    if (feed == null || !threadIdIsRss(feed.id) || feed.rssItemKeys().isNotEmpty() || threadIdIsAllFeeds(feed.id)) {
        return emptyList()
    }
    return coreAccounts
        .filter { accountSummaryIsRss(it) }
        .sortedBy { it.id != feed.accountId }
        .map { account ->
            val folders =
                foldersByAccount[account.id]
                    .orEmpty()
                    .ifEmpty { listOf(FolderSummary(account.id, INBOX_FOLDER, role = INBOX_FOLDER)) }
            FeedMoveTarget(
                accountId = account.id,
                accountLabel = account.displayName.ifBlank { account.email.ifBlank { account.id } },
                inboxName = feedTitle,
                folders = folders.sortedBy { it.role != INBOX_FOLDER },
            )
        }
}

/** The "Move to" of [feed]'s page, or null where it is no feed of its own;
 *  moving it to another account runs [onMovedAway]. */
internal fun MeronMobileState.feedMove(
    feed: ThreadSummary?,
    feedTitle: String,
    open: Boolean,
    setOpen: (Boolean) -> Unit,
    onMovedAway: () -> Unit,
): FeedMove? {
    val targets = feedMoveTargets(feed, feedTitle)
    if (feed == null || targets.isEmpty()) return null
    val currentFolderId = feed.folder.ifBlank { INBOX_FOLDER }
    // Nowhere else to go, once its account's folders are known: no "Move to".
    val elsewhere =
        targets.any { target ->
            target.accountId != feed.accountId ||
                target.folders.any { !it.name.equals(currentFolderId, ignoreCase = true) }
        }
    if (!elsewhere && !foldersByAccount[feed.accountId].isNullOrEmpty()) return null
    return FeedMove(
        targets = targets,
        currentAccountId = feed.accountId,
        currentFolderId = currentFolderId,
        open = open,
        setOpen = setOpen,
        onMove = { accountId, folderId -> moveFeed(feed, accountId, folderId, onMovedAway) },
    )
}

/** Read every RSS account's folders, for a feed's "Move to". */
internal fun MeronMobileState.loadFeedMoveTargets() {
    coreAccounts.filter { accountSummaryIsRss(it) }.forEach { ensureAccountFolders(it.id) }
}
