package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.filled.Add
import androidx.compose.ui.input.key.key
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddRssFeedParams
import jp.nonbili.meron.shared.FolderListParams
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.RssFeedSettings
import jp.nonbili.meron.shared.StarredItemsParams
import jp.nonbili.meron.shared.SyncMailParams
import jp.nonbili.meron.shared.SyncRssParams
import jp.nonbili.meron.shared.ThreadListParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.parseFolderListResponse
import jp.nonbili.meron.shared.parseStarredItemsPage
import jp.nonbili.meron.shared.parseSyncNewMessages
import jp.nonbili.meron.shared.parseThreadListPage
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.shouldBackgroundRefreshAccount
import jp.nonbili.meron.shared.withAllFeedsLabel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Header pages fetched from the server per folder sync. A mailbox with no local
// threads yet blocks first paint on this fetch, so it starts with the smaller
// page and deepens to the full one in the background once the list is showing.
internal const val MAILBOX_SYNC_LIMIT = 250
internal const val MAILBOX_FIRST_SYNC_LIMIT = 50

// Header rows one thread-list page holds, per account. Mirrors the core's own
// default (thread_list::DEFAULT_LIMIT) so an unpaged mailbox reads exactly what
// it did before this became explicit.
internal const val MAILBOX_PAGE_SIZE = 50

// Ceiling on the depth an event-driven reload re-requests. Reloads run on every
// sync event, so a mailbox paged very deep would otherwise make each one
// progressively more expensive; past this the list falls back to re-paging.
internal const val MAILBOX_MAX_RELOAD_DEPTH = 500

// Sync events arrive in bursts — cold start alone fires one catch-up sync per
// account per watched folder (INBOX and Sent), plus body prefetch and thread-gap
// fills. Each reload is a full store re-read that repaints the list, so coalesce
// them into one instead of running the burst back to back.
internal const val MAILBOX_RELOAD_DEBOUNCE_MS = 400L

internal fun MeronMobileState.persistMailSearchScope(next: SearchScope) {
    if (mailSearchScope == next) return
    mailSearchScope = next
    saveMailSearchScope(prefs, next)
    if (mailSearch.isNotBlank()) syncCoreThreads(syncFirst = false)
}

internal fun mailboxCacheKey(
    accountId: String,
    folderId: String,
    query: String,
    filter: FilterMode,
    attachmentsOnly: Boolean = false,
    searchScope: SearchScope = SearchScope.All,
): MailboxCacheKey =
    MailboxCacheKey(
        accountId = accountId.ifBlank { UNIFIED_ACCOUNT_ID },
        folderId =
            when {
                folderId.isBlank() || folderId.equals(INBOX_FOLDER, ignoreCase = true) -> INBOX_FOLDER
                accountId.isBlank() || accountId == UNIFIED_ACCOUNT_ID -> folderId.lowercase()
                else -> folderId
            },
        query = query.trim(),
        filter = filter,
        attachmentsOnly = attachmentsOnly,
        // Scope only shapes a search; an unsearched list is the same either way.
        searchScope = if (query.isBlank()) SearchScope.All else searchScope,
    )

internal fun mailboxSyncKey(
    accountId: String,
    folderId: String,
): MailboxCacheKey = mailboxCacheKey(accountId, folderId, "", FilterMode.All)

private fun MeronMobileState.cacheVisibleMailbox() {
    if (!initialThreadsLoaded) return
    val accountId = selectedCoreAccountId.ifBlank { UNIFIED_ACCOUNT_ID }
    val folderId = selectedCoreFolder.ifBlank { INBOX_FOLDER }
    val key = visibleMailboxKey ?: mailboxCacheKey(accountId, folderId, mailSearch, mailFilter, mailAttachmentsOnly, mailSearchScope)
    mailboxCache =
        mailboxCache +
        (
            key to
                MailboxLoadResult(
                    folders = coreFolders,
                    folder = folderId,
                    threads = withLocalDraftFlags(threadRemovalGuard.filter(coreThreads)),
                    nextCursor = mailboxCursor,
                    accountCursors = mailboxAccountCursors,
                    pageDepth = mailboxPageDepth,
                )
        )
}

private fun MeronMobileState.restoreCachedMailbox(
    accountId: String,
    folderId: String,
): Boolean {
    val key = mailboxCacheKey(accountId, folderId, mailSearch, mailFilter, mailAttachmentsOnly, mailSearchScope)
    val cached = mailboxCache[key] ?: return false
    coreFolders = reconcileFolderUnread(cached.folders, folderReadGuard.version)
    if (cached.folders.isNotEmpty()) {
        foldersByAccount = foldersByAccount + reconcileFolderUnread(cached.folders, folderReadGuard.version).groupBy { it.accountId }
    }
    selectedCoreFolder = cached.folder
    coreThreads = withLocalDraftFlags(threadRemovalGuard.filter(cached.threads))
    visibleMailboxKey = key
    mailboxCursor = cached.nextCursor
    mailboxAccountCursors = cached.accountCursors
    mailboxPageDepth = cached.pageDepth
    initialThreadsLoaded = true
    errorBanner = null
    return true
}

internal fun MeronMobileState.selectCoreMailbox(
    accountId: String,
    folderId: String = loadMailFolderForAccount(prefs, accountId),
) {
    cacheVisibleMailbox()
    selectedCoreAccountId = accountId.ifBlank { UNIFIED_ACCOUNT_ID }
    selectedCoreFolder = folderId.ifBlank { INBOX_FOLDER }
    saveLastMailLocation(prefs, selectedCoreAccountId, selectedCoreFolder)
    selectedCoreThread = null
    selectedMailThreadIds = emptySet()
    mailSelectionMenuOpen = false
    messages = emptyList()
    messageCursor = ""
    loadingMoreMessages = false
    if (!restoreCachedMailbox(selectedCoreAccountId, selectedCoreFolder)) {
        coreFolders = if (isMergedAccount(selectedCoreAccountId)) coreFolders else emptyList()
        coreThreads = emptyList()
        visibleMailboxKey = null
        mailboxCursor = ""
        mailboxAccountCursors = emptyMap()
        mailboxPageDepth = MAILBOX_PAGE_SIZE
        initialThreadsLoaded = false
    }
}

internal fun MeronMobileState.openCoreMailbox(
    accountId: String,
    folderId: String = loadMailFolderForAccount(prefs, accountId),
) {
    selectCoreMailbox(accountId, folderId)
    syncCoreThreads(syncFirst = false, syncUnfetched = true)
}

// Whether a core sync event changes what the visible thread list shows. Events
// fire per account and per watched folder — the foreground watchers alone cover
// every account's INBOX *and* Sent — so reloading on all of them re-reads a
// mailbox that did not change. Blank fields mean "unknown" (folder-list syncs
// carry no folder) and reload rather than risk going stale.
internal fun mailEventAffectsVisibleMailbox(
    eventAccount: String,
    eventFolder: String,
    selectedAccountId: String,
    selectedFolder: String,
    unifiedAccountIds: Set<String>,
    unifiedFoldersByAccount: Map<String, List<FolderSummary>> = emptyMap(),
): Boolean {
    if (eventAccount.isBlank()) return true
    val visibleAccount = selectedAccountId.ifBlank { UNIFIED_ACCOUNT_ID }
    val accountMatches =
        if (visibleAccount == UNIFIED_ACCOUNT_ID) {
            eventAccount in unifiedAccountIds
        } else {
            eventAccount == visibleAccount
        }
    if (!accountMatches) return false
    // A feed account syncs as one "inbox", but its folders list feeds too.
    if (eventAccount.startsWith("rss-") && visibleAccount == eventAccount) return true
    // A starred item can live in any folder, so any event from an account the
    // listing covers can change it.
    if (visibleAccount == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(selectedFolder)) return true
    if (eventFolder.isBlank()) return true
    val visibleFolder =
        if (visibleAccount == UNIFIED_ACCOUNT_ID) {
            unifiedAccountFolder(
                unifiedFoldersByAccount[eventAccount].orEmpty(),
                selectedFolder,
            ) ?: return false
        } else {
            selectedFolder.ifBlank { INBOX_FOLDER }
        }
    return eventFolder.equals(visibleFolder, ignoreCase = true)
}

/** Whether the selected mail list could change with [eventAccount]'s
 *  [eventFolder]; see [mailEventAffectsVisibleMailbox]. */
internal fun MeronMobileState.mailEventAffectsVisibleMailbox(
    eventAccount: String,
    eventFolder: String,
): Boolean {
    if (isViewAccount(selectedCoreAccountId)) {
        return eventAccount.isBlank() ||
            viewFoldersOf(selectedCoreAccountId).any {
                // Someone's row tells the last mail with them, a reply in Sent too.
                it.accountId == eventAccount && (eventFolder.isBlank() || showsPeople() || it.folderId.equals(eventFolder, ignoreCase = true))
            }
    }
    return mailEventAffectsVisibleMailbox(
        eventAccount = eventAccount,
        eventFolder = eventFolder,
        selectedAccountId = selectedCoreAccountId,
        selectedFolder = selectedCoreFolder,
        unifiedAccountIds =
            coreAccounts
                .filter { isUnifiedStarredFolder(selectedCoreFolder) || it.includedInUnified }
                .map { it.id }
                .toSet(),
        unifiedFoldersByAccount = foldersByAccount,
    )
}

// Reload the visible mailbox off a sync event when the event actually concerns
// it, coalescing the burst that arrives on cold start (and whenever several
// accounts sync at once) into a single re-read.
internal fun MeronMobileState.reloadVisibleMailboxFor(
    eventAccount: String,
    eventFolder: String,
) {
    val affected = mailEventAffectsVisibleMailbox(eventAccount, eventFolder)
    if (!affected) {
        Log.i("MailLoad", "reload skipped unrelated event account=$eventAccount folder=$eventFolder")
        return
    }
    // A fixed window rather than a resettable debounce: a steady event stream (a
    // long first sync on a large mailbox) would keep pushing a resettable timer
    // back and the list would never refresh. Events arriving inside the window
    // need no reload of their own — the one already scheduled re-reads the store
    // after they have landed in it.
    if (mailboxReloadJob?.isActive == true) return
    mailboxReloadJob =
        scope.launch {
            delay(MAILBOX_RELOAD_DEBOUNCE_MS)
            syncCoreThreads(
                accountOverride = selectedCoreAccountId,
                folderOverride = selectedCoreFolder,
                syncFirst = false,
            )
        }
}

// How many further pages a reload may read to get back to the oldest row shown.
internal const val MAILBOX_RELOAD_TOP_UP_PAGES = 10

/**
 * Read on from a reload's [first] page, with [nextPage], until it reaches back
 * to [oldestShown], the oldest row the list showed before. The page depth is
 * only a first guess at how far the reader had scrolled: the core may read past
 * it (an attachments-filtered page skips empty stretches, and its limit counts
 * messages, which group into fewer threads), and the reload cap stops short of
 * a very deep list. Returns the pages joined, and the depth read.
 */
internal suspend fun readMailboxToOldestShown(
    first: MailboxLoadResult,
    listLimit: Int,
    oldestShown: Long?,
    nextPage: suspend (beforeCursor: String, accountCursors: Map<String, String>) -> MailboxLoadResult,
): Pair<MailboxLoadResult, Int> {
    var result = first
    var readDepth = listLimit
    var extra = 0
    while (
        oldestShown != null &&
        result.nextCursor.isNotBlank() &&
        extra < MAILBOX_RELOAD_TOP_UP_PAGES &&
        (result.threads.minOfOrNull { it.dateEpochSeconds } ?: Long.MAX_VALUE) > oldestShown
    ) {
        val more = nextPage(result.nextCursor, result.accountCursors)
        val ids = result.threads.map { it.id }.toSet()
        result =
            result.copy(
                threads = (result.threads + more.threads.filterNot { it.id in ids }).sortedByDescending { it.dateEpochSeconds },
                nextCursor = more.nextCursor,
                accountCursors = more.accountCursors,
                searchIncomplete = result.searchIncomplete || more.searchIncomplete,
            )
        readDepth = (readDepth + MAILBOX_PAGE_SIZE).coerceAtMost(MAILBOX_MAX_RELOAD_DEPTH)
        extra++
    }
    return result to readDepth
}

/** The least time between two quiet fetches of the other accounts. */
private const val OTHER_ACCOUNTS_SYNC_INTERVAL_MS = 60_000L

/** The accounts whose inbox a load of [accountId]'s list already fetches: every
 *  account in the unified inbox for the unified view, those a custom view lists
 *  the inbox of, else just that one. */
private fun MeronMobileState.accountsCoveredBy(accountId: String): Set<String> =
    if (accountId == UNIFIED_ACCOUNT_ID) {
        coreAccounts.filter { it.includedInUnified }.map { it.id }.toSet()
    } else if (isViewAccount(accountId)) {
        viewFoldersOf(accountId)
            .filter { it.folderId.equals(INBOX_FOLDER, ignoreCase = true) }
            .map { it.accountId }
            .toSet()
    } else {
        setOf(accountId)
    }

/** Fetch [account]'s [folder] from the server: an RSS account refreshes its
 *  feeds, a mail account syncs the folder with managed-Gmail token upkeep.
 *  Returns the core's response, which may carry `new_messages`. */
internal suspend fun MeronMobileState.syncAccountFromServer(
    client: MobileMailCommandClient,
    account: AccountSummary,
    folder: String,
    limit: Int,
): String =
    if (accountSummaryIsRss(account)) {
        client.syncRss(SyncRssParams(accountId = account.id))
    } else {
        withManagedGoogleAuth(client, account.id) {
            client.sync(
                SyncMailParams(
                    accountId = account.id,
                    folderId = folder,
                    limit = limit,
                    folders = true,
                    deferTail = true,
                ),
            )
        }
    }

/**
 * Fetch the inbox of every account the visible list does not, so new mail
 * and unread counts for those accounts show without opening them first.
 * Before this, a sync on mobile only reached the account on screen (or the
 * unified inbox's accounts), and the others waited for the background worker
 * or for the user to open them.
 *
 * Runs quietly: nothing blocks, failures are only logged, and it runs at most
 * once a minute. With live push on, IDLE already keeps every mail account
 * current, so only RSS accounts are fetched; and not those either on a server
 * that fetches feeds as they fall due by itself. A UI-invoked sync emits no
 * `mail.synced` or `mail.newMessages`, so this does their work itself: it
 * posts the notifications for the arrivals it found unless the inbox list on
 * screen shows them (the worker's next sync won't see them as new), then
 * re-reads the account's folder counts and reloads the visible list, any
 * Kanban column that shows its inbox, and an open conversation of the account. [skipAccountId] names the visible list's
 * account (or the unified view) when that list fetches those inboxes itself;
 * null fetches every account.
 */
internal fun MeronMobileState.syncOtherAccountsInBackground(skipAccountId: String?) {
    if (!coreLoaded || otherAccountsSyncing) return
    val now = currentTimeMillis()
    if (now - otherAccountsSyncedAtMillis < OTHER_ACCOUNTS_SYNC_INTERVAL_MS) return
    val covered = skipAccountId?.let { accountsCoveredBy(it) }.orEmpty()
    val targets =
        coreAccounts.filter {
            it.id !in covered &&
                shouldBackgroundRefreshAccount(it.id, it.paused, it.needsReconnect) &&
                (!liveMailPushEnabled || accountSummaryIsRss(it))
        }
    if (targets.isEmpty()) return
    otherAccountsSyncing = true
    otherAccountsSyncedAtMillis = now
    scope.launch {
        try {
            val client = MobileMailCommandClient(core)
            val feedsScheduled =
                targets.any { accountSummaryIsRss(it) } &&
                    withContext(ioDispatcher) { core.remote?.schedulesFeeds() ?: false }
            for (queued in targets) {
                if (feedsScheduled && accountSummaryIsRss(queued)) continue
                // Slow fetches give the user time to pause or remove a queued
                // account; rss.sync does not check the paused setting itself.
                val account = coreAccounts.firstOrNull { it.id == queued.id } ?: continue
                if (!shouldBackgroundRefreshAccount(account.id, account.paused, account.needsReconnect)) continue
                val response =
                    runCatching {
                        withContext(ioDispatcher) {
                            requireCoreOk(syncAccountFromServer(client, account, INBOX_FOLDER, MAILBOX_SYNC_LIMIT))
                        }
                    }.onFailure {
                        if (it is CancellationException) throw it
                        Log.w("MailLoad", "background sync of other account failed account=${account.id}", it)
                    }.getOrNull() ?: continue
                // The arrivals are stored now: a later sync won't report them
                // again, so alert before anything else can fail.
                val newMessages = parseSyncNewMessages(response)
                if (newMessages != null && !inboxListShowsArrivals(account.id)) mobileHost.notifyNewMail(newMessages)
                if (coreAccounts.none { it.id == account.id }) continue
                refreshFolderCountsFor(account.id)
                reloadVisibleMailboxFor(account.id, INBOX_FOLDER)
                refreshKanbanColumnsForMailEvent(account.id, INBOX_FOLDER)
                refreshOpenThreadFor(account.id)
            }
        } finally {
            otherAccountsSyncing = false
        }
    }
}

/** Whether the user is looking at a list that shows [accountId]'s new inbox
 *  mail: the Mail screen on that inbox (or a unified one including it), with
 *  no search or filter that could hide the arrivals. */
internal fun MeronMobileState.inboxListShowsArrivals(accountId: String): Boolean =
    screen == Screen.Mail &&
        mailSearch.isBlank() &&
        // A saved search hides arrivals its query does not match, and a list of
        // people those that aren't between two people.
        customViewFor(selectedCoreAccountId)?.let { it.isSavedSearch || it.listsPeople } != true &&
        mailFilter == FilterMode.All &&
        !mailAttachmentsOnly &&
        !isUnifiedStarredFolder(selectedCoreFolder) &&
        mailEventAffectsVisibleMailbox(accountId, INBOX_FOLDER)

/** Re-read [accountId]'s folder unread counts from the store, for an account
 *  whose mail changed while another one is on screen: the drawer and account
 *  switcher otherwise keep the counts from when it was last opened. */
internal suspend fun MeronMobileState.refreshFolderCountsFor(accountId: String) {
    if (!coreLoaded || accountId.isBlank()) return
    val account = coreAccounts.firstOrNull { it.id == accountId } ?: return
    val version = folderReadGuard.version
    runCatching {
        withContext(ioDispatcher) { loadAccountFolders(MobileMailCommandClient(core), account) }
    }.onSuccess { folders ->
        if (folders.isNotEmpty() && coreAccounts.any { it.id == accountId }) {
            foldersByAccount = foldersByAccount + (accountId to reconcileFolderUnread(folders, version))
        }
    }.onFailure {
        if (it is CancellationException) throw it
        Log.w("MailLoad", "refresh folder counts failed account=$accountId", it)
    }
}

internal fun MeronMobileState.syncCoreThreads(
    accountOverride: String? = null,
    folderOverride: String? = null,
    syncFirst: Boolean = true,
    successStatus: String? = null,
    scrollToTopOnSuccess: Boolean = false,
    refreshSearch: Boolean = false,
    syncUnfetched: Boolean = false,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val accountId = accountOverride ?: selectedCoreAccountId.ifBlank { UNIFIED_ACCOUNT_ID }
    val requestedFolder = folderOverride ?: selectedCoreFolder.ifBlank { INBOX_FOLDER }
    val unifiedStarred = accountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(requestedFolder)
    val isView = isViewAccount(accountId)
    // A list of people is searched and filtered by PeopleState; its folders
    // are read here only to fetch their mail.
    val listsPeople = showsPeople(accountId)
    if (accountId == selectedCoreAccountId) loadPeople(onlyNew = true)
    val query = if (listsPeople) "" else mailSearch
    val searchScope = mailSearchScope
    val filter = if (listsPeople) FilterMode.All else mailFilter
    val attachmentsOnly = !listsPeople && mailAttachmentsOnly
    val selectedAccounts = listedAccounts(accountId)
    // A fetch from the server for this list is a fetch for the user's other
    // accounts too, so their new mail doesn't wait until they are opened.
    // Only a list of inboxes fetches its accounts' inboxes itself: Unified
    // Starred, another folder (Sent, say) and an empty unified view leave them
    // all to the quiet fetch. An RSS account's own list always syncs its feeds.
    if (syncFirst) {
        val fetchesOwnInboxes =
            !unifiedStarred &&
                selectedAccounts.isNotEmpty() &&
                if (accountId == UNIFIED_ACCOUNT_ID) {
                    unifiedFolderRole(requestedFolder) == INBOX_FOLDER
                } else {
                    requestedFolder.equals(INBOX_FOLDER, ignoreCase = true) || accountSummaryIsRss(selectedAccounts.first())
                }
        syncOtherAccountsInBackground(skipAccountId = accountId.takeIf { fetchesOwnInboxes || isView })
    }
    // The core answers for a view with no folders here: an empty list.
    if (selectedAccounts.isEmpty() && !unifiedStarred && !isView) {
        Log.w("MailLoad", "syncCoreThreads no selected accounts account=$accountId folder=$requestedFolder")
        // Someone who only chats has no mail to be told about.
        if (coreAccounts.isNotEmpty()) {
            status = trs(if (accountId == UNIFIED_ACCOUNT_ID) "mobile.status.noAccountsInUnified" else "mobile.status.noAccountSelected")
        }
        initialThreadsLoaded = true
        return
    }
    val requestKey = mailboxCacheKey(accountId, requestedFolder, query, filter, attachmentsOnly, searchScope)
    val mailbox = mailboxSyncKey(accountId, requestedFolder)
    // Changing the search or filters replaces the list read. Its first server
    // sync still belongs to the same folder, and the replacement can join it.
    val openingMailbox = !syncFirst && !unifiedStarred && (syncUnfetched || activeInitialMailboxKey == mailbox)
    if (syncing && activeMailboxLoadKey == requestKey) {
        Log.i("MailLoad", "sync skipped duplicate account=$accountId folder=$requestedFolder")
        deferredMailboxReload =
            DeferredMailboxReload(
                key = requestKey,
                refreshSearch = refreshSearch || deferredMailboxReload?.takeIf { it.key == requestKey }?.refreshSearch == true,
                syncUnfetched = openingMailbox || deferredMailboxReload?.takeIf { it.key == requestKey }?.syncUnfetched == true,
            )
        return
    }
    val requestToken = activeMailboxLoadToken + 1
    activeMailboxLoadToken = requestToken
    activeMailboxLoadKey = requestKey
    activeInitialMailboxKey = mailbox.takeIf { openingMailbox }
    val folderGeneration = mailboxFolderGeneration
    // This load reads the store after anything a skipped reload was reacting to.
    deferredMailboxReload = null
    activeMailboxLoadStartedAtMillis = currentTimeMillis()
    blockingMailboxLoadWarned = false
    blockingMailboxLoadSlow = false
    syncing = true
    syncingUnfetchedMailbox = false
    // A mailbox with no local threads yet blocks first paint on the server
    // fetch: sync a small first page now and deepen in the background below.
    val firstLoad = !initialThreadsLoaded
    val syncLimit = if (firstLoad) MAILBOX_FIRST_SYNC_LIMIT else MAILBOX_SYNC_LIMIT
    // Re-read as deep as the visible mailbox has already been paged. Reloads run
    // on every sync event, and reading only the first page here would drop the
    // pages the user scrolled through — the list shrinks under them, the keyed
    // scroll anchor disappears, and the position clamps to the end. A request for
    // a *different* mailbox (folder switch, new search, filter change) starts at
    // one page, since that list is not on screen yet.
    val reloadingVisible = visibleMailboxKey == requestKey
    val listLimit =
        if (reloadingVisible) {
            mailboxPageDepth.coerceIn(MAILBOX_PAGE_SIZE, MAILBOX_MAX_RELOAD_DEPTH)
        } else {
            MAILBOX_PAGE_SIZE
        }
    val oldestShown = if (reloadingVisible) coreThreads.minOfOrNull { it.dateEpochSeconds } else null
    Log.i(
        "MailLoad",
        "sync start account=$accountId folder=$requestedFolder accounts=${selectedAccounts.size} syncFirst=$syncFirst limit=$syncLimit listLimit=$listLimit query=${query.isNotBlank()} filter=${filter.protocolValue()}",
    )
    scope.launchThreadListRead(threadRemovalGuard) { read ->
        val folderReadVersion = folderReadGuard.version

        fun listedThreads(result: MailboxLoadResult) = withLocalDraftFlags(withoutLocallyDiscardedThreads(read.filter(result.threads)))

        runCatching {
            val client = MobileMailCommandClient(core)

            suspend fun readPage(
                syncFirst: Boolean = false,
                beforeCursor: String? = null,
            ): MailboxLoadResult =
                withContext(ioDispatcher) {
                    if (unifiedStarred) {
                        // The starred listing spans folders, so there is no mailbox
                        // to sync first: the core reads whatever the accounts'
                        // own syncs have already starred.
                        loadUnifiedStarred(
                            client = client,
                            query = query,
                            filter = filter,
                            attachmentsOnly = attachmentsOnly,
                            beforeCursor = beforeCursor,
                            limit = if (beforeCursor == null) listLimit else MAILBOX_PAGE_SIZE,
                        )
                    } else if (accountId == UNIFIED_ACCOUNT_ID) {
                        loadUnifiedInbox(
                            client = client,
                            accounts = selectedAccounts,
                            query = query,
                            searchScope = searchScope,
                            filter = filter,
                            attachmentsOnly = attachmentsOnly,
                            syncFirst = syncFirst,
                            beforeCursor = beforeCursor,
                            syncLimit = syncLimit,
                            listLimit = listLimit,
                            refreshSearch = refreshSearch,
                            folderRole = requestedFolder,
                        )
                    } else if (isView) {
                        loadCustomView(
                            client = client,
                            viewAccount = accountId,
                            accounts = selectedAccounts,
                            query = query,
                            searchScope = searchScope,
                            filter = filter,
                            attachmentsOnly = attachmentsOnly,
                            beforeCursor = beforeCursor,
                            listLimit = listLimit,
                            refreshSearch = refreshSearch,
                        )
                    } else {
                        loadAccountInbox(
                            client,
                            selectedAccounts.first(),
                            requestedFolder,
                            query = query,
                            searchScope = searchScope,
                            filter = filter,
                            attachmentsOnly = attachmentsOnly,
                            syncFirst = syncFirst,
                            beforeCursor = beforeCursor,
                            syncLimit = syncLimit,
                            listLimit = listLimit,
                            refreshSearch = refreshSearch,
                        )
                    }
                }
            // One folder failing leaves the view's others fetched and listed.
            val viewSyncFailure = if (isView && syncFirst) syncViewFolders(client, accountId, selectedAccounts) else null
            var first = readPage(syncFirst)
            val targets = if (openingMailbox) first.unfetchedMailboxes(selectedAccounts, accountId) else emptyList()
            val initialSyncFailure =
                if (targets.isNotEmpty() &&
                    activeMailboxLoadToken == requestToken &&
                    accountId == selectedCoreAccountId &&
                    folderGeneration == mailboxFolderGeneration
                ) {
                    if (coreThreads.isEmpty() && first.threads.isNotEmpty()) {
                        showMailboxPage(accountId, requestKey, first, listedThreads(first), listLimit, folderReadVersion)
                    }
                    syncingUnfetchedMailbox = true
                    val failure = syncUnfetchedMailboxes(client, targets)
                    first = readPage()
                    failure
                } else {
                    viewSyncFailure
                }
            val (result, readDepth) =
                withContext(ioDispatcher) {
                    readMailboxToOldestShown(
                        first = first,
                        listLimit = listLimit,
                        oldestShown = oldestShown,
                    ) { beforeCursor, _ ->
                        readPage(beforeCursor = beforeCursor)
                    }
                }
            Triple(result, readDepth, initialSyncFailure)
        }.onSuccess { (result, readDepth, initialSyncFailure) ->
            val resultKey = mailboxCacheKey(accountId, result.folder, query, filter, attachmentsOnly, searchScope)
            // A read begun before a folder rename holds the old names.
            if (folderGeneration == mailboxFolderGeneration) {
                mailboxCache =
                    mailboxCache +
                    (
                        resultKey to
                            result.copy(threads = listedThreads(result), pageDepth = readDepth)
                    )
            }
            if (folderGeneration != mailboxFolderGeneration &&
                activeMailboxLoadToken == requestToken &&
                accountId == selectedCoreAccountId
            ) {
                // Still the current load, but read before a folder rename: read
                // again rather than show the old names.
                finishMailboxLoad()
                deferredMailboxReload = null
                syncCoreThreads(syncFirst = false, syncUnfetched = openingMailbox)
                return@onSuccess
            }
            if (activeMailboxLoadToken != requestToken || accountId != selectedCoreAccountId) {
                // A selection change without a replacement load still owns the
                // loading flags. An older request must leave a newer load alone.
                if (activeMailboxLoadToken == requestToken) {
                    finishMailboxLoad()
                    deferredMailboxReload = null
                }
                Log.w("MailLoad", "sync ignored stale result account=$accountId folder=${result.folder} threads=${result.threads.size}")
                return@onSuccess
            }
            val wasInitialLoad = !initialThreadsLoaded
            val existingIds = coreThreads.map { it.id }.toSet()
            val folder = result.folder
            val parsedThreads = listedThreads(result)
            showMailboxPage(accountId, resultKey, result, parsedThreads, readDepth, folderReadVersion)
            // The open conversation is deliberately left alone here. A refresh
            // returns one page of one mailbox, so the open thread being absent
            // means nothing (it may sit past the page limit, or belong to
            // another account/folder when opened from kanban, starred or a
            // notification). Clearing it on that basis raced every thread open
            // — background syncs run continuously — and left the thread screen
            // with no summary and no messages, spinning forever. Selections
            // that really go away are cleared by the move/archive paths.
            finishMailboxLoad()
            errorBanner = null
            val syncKey = mailboxSyncKey(accountId, folder)
            if (initialSyncFailure != null) {
                initialMailboxSyncFailed = syncKey
                reportMailboxSyncFailure(accountId, folder, initialSyncFailure)
            } else if (initialMailboxSyncFailed != syncKey || result.unfetchedMailboxes(selectedAccounts, accountId).isEmpty()) {
                if (initialMailboxSyncFailed == syncKey) initialMailboxSyncFailed = null
                syncError = null
            }
            if (scrollToTopOnSuccess) {
                mailListScrollToTopRequest += 1
            }
            val newCount = if (!wasInitialLoad && syncFirst) parsedThreads.count { it.id !in existingIds } else 0
            // Recovery and background reads must leave a transfer failure visible.
            if (!statusIsError && initialSyncFailure == null) {
                status = successStatus
                    ?: if (result.searchIncomplete) {
                        // The server half of the search failed; the list is only what
                        // this device has cached, so older matches may be missing.
                        trs("threads.searchServerUnavailable")
                    } else if (newCount > 0) {
                        trs("notify.newMessageCount", mapOf("count" to newCount))
                    } else {
                        ""
                    }
            }
            Log.i(
                "MailLoad",
                "sync success account=$accountId folder=$folder threads=${parsedThreads.size} cursor=${mailboxCursor.isNotBlank()} accountCursors=${mailboxAccountCursors.size} initialThreadsLoaded=$initialThreadsLoaded syncing=$syncing",
            )
            // Search is cache-first on mobile: paint indexed matches before
            // starting the potentially expensive IMAP search. The second load
            // leaves those matches visible and replaces them when it completes.
            // A saved search is a search, typed into or not.
            val searching = query.isNotBlank() || customViewFor(accountId)?.isSavedSearch == true
            if (searching && mailSearch == query && mailSearchScope == searchScope && !refreshSearch) {
                syncCoreThreads(
                    accountOverride = accountId,
                    folderOverride = folder,
                    syncFirst = false,
                    refreshSearch = true,
                    syncUnfetched = !openingMailbox && !syncFirst && deferredMailboxReload?.syncUnfetched == true,
                )
            }
            // After the live search above: it reads the store afresh and so
            // stands in for a reload that stepped aside. Re-running that reload
            // first would start a cache read the live search then steps aside
            // for, and the two would take turns for good.
            runDeferredMailboxReload(requestKey, accountId, requestedFolder, allowUnfetchedSync = !openingMailbox && !syncFirst)
            // A view's folders were fetched at full depth.
            if (firstLoad && syncFirst && !unifiedStarred && !isView) {
                deepenMailboxSync(accountId, folder, selectedAccounts)
            }
        }.onFailure {
            if (it is CancellationException) throw it
            if (activeMailboxLoadToken != requestToken || accountId != selectedCoreAccountId) {
                if (activeMailboxLoadToken == requestToken) {
                    finishMailboxLoad()
                    deferredMailboxReload = null
                }
                Log.w("MailLoad", "sync ignored stale failure account=$accountId", it)
                return@onFailure
            }
            if (openingMailbox) initialMailboxSyncFailed = mailbox
            finishMailboxLoad()
            runDeferredMailboxReload(requestKey, accountId, requestedFolder, allowUnfetchedSync = !openingMailbox && !syncFirst)
            errorBanner = null
            reportMailboxSyncFailure(accountId, requestedFolder, it)
        }
    }
}

private fun MeronMobileState.showMailboxPage(
    accountId: String,
    key: MailboxCacheKey,
    result: MailboxLoadResult,
    threads: List<ThreadSummary>,
    readDepth: Int,
    folderReadVersion: Long,
) {
    coreFolders = reconcileFolderUnread(result.folders, folderReadVersion)
    if (result.folders.isNotEmpty()) {
        foldersByAccount = foldersByAccount + coreFolders.groupBy { it.accountId }
    }
    clearMissingStartupFolder(accountId, result.folders)
    selectedCoreFolder = result.folder
    saveLastMailLocation(prefs, accountId, result.folder)
    coreThreads = threads
    visibleMailboxKey = key
    mailboxCursor = result.nextCursor
    mailboxAccountCursors = result.accountCursors
    mailboxPageDepth = readDepth
    initialThreadsLoaded = true
}

private fun MailboxLoadResult.unfetchedMailboxes(
    accounts: List<AccountSummary>,
    accountId: String,
): List<Pair<String, String>> {
    val folders = if (folderSynced == false && !isMergedAccount(accountId)) listOf(accountId to folder) else unsyncedFolders
    return folders.filter { (id, _) -> accounts.any { it.id == id && it.fetchable } }
}

private val AccountSummary.fetchable: Boolean get() = !paused && !needsReconnect && !accountSummaryIsRss(this)

/** The accounts a list of [accountId] reads: each one in the unified inbox,
 *  those a custom view names, or just that one. */
private fun MeronMobileState.listedAccounts(accountId: String): List<AccountSummary> =
    when {
        accountId == UNIFIED_ACCOUNT_ID -> coreAccounts.filter { it.includedInUnified }
        isViewAccount(accountId) -> viewAccounts(accountId)
        else -> coreAccounts.filter { it.id == accountId }
    }

/** The accounts the view [viewAccount] names folders of, known here yet or not. */
private fun MeronMobileState.viewAccounts(viewAccount: String): List<AccountSummary> {
    val ids =
        customViewFor(viewAccount)
            ?.folders
            .orEmpty()
            .map { it.accountId }
            .toSet()
    return coreAccounts.filter { it.id in ids && !accountSummaryIsRss(it) }
}

/** Fetch the folders of the view [viewAccount], its [accounts] side by side.
 *  Returns the first failure. */
private suspend fun MeronMobileState.syncViewFolders(
    client: MobileMailCommandClient,
    viewAccount: String,
    accounts: List<AccountSummary>,
): AccountSyncException? =
    coroutineScope {
        accounts
            .filter { it.fetchable }
            .map { account ->
                async {
                    val listFailure = refreshMissingViewFolders(client, viewAccount, account)
                    val folders = viewFoldersOf(viewAccount).filter { it.accountId == account.id }.map { it.accountId to it.folderId }
                    // The folders known here are fetched either way.
                    val syncFailure = syncUnfetchedMailboxes(client, folders, refreshFolderList = true)
                    listFailure ?: syncFailure
                }
            }.awaitAll()
            .firstOrNull { it != null }
    }

/** A synced view can name a folder made on another device, which the folder list
 *  here lacks: ask the server for [account]'s list when one is missing. */
private suspend fun MeronMobileState.refreshMissingViewFolders(
    client: MobileMailCommandClient,
    viewAccount: String,
    account: AccountSummary,
): AccountSyncException? {
    val shown = viewFoldersOf(viewAccount).map(::customViewFolderKey).toSet()
    val named = customViewFor(viewAccount)?.folders.orEmpty().filter { it.accountId == account.id }
    if (named.all { customViewFolderKey(it) in shown }) return null
    return try {
        withSyncAccountContext(account.id) {
            withContext(ioDispatcher) { syncAccountFromServer(client, account, INBOX_FOLDER, limit = 1) }
        }
        refreshFolderCountsFor(account.id)
        null
    } catch (failure: AccountSyncException) {
        failure
    }
}

private suspend fun MeronMobileState.syncUnfetchedMailboxes(
    client: MobileMailCommandClient,
    folders: List<Pair<String, String>>,
    /** Also refresh each account's folder list, once, with its first folder. */
    refreshFolderList: Boolean = false,
): AccountSyncException? {
    var failure: AccountSyncException? = null
    val listed = mutableSetOf<String>()
    for ((account, folder) in folders) {
        val withFolderList = refreshFolderList && listed.add(account)
        val key = mailboxSyncKey(account, folder)
        // Reopening a folder while its first fetch runs can use the same result.
        val sync =
            initialMailboxSyncs.getOrPut(key) {
                scope.async(ioDispatcher) {
                    try {
                        withSyncAccountContext(account) {
                            withManagedGoogleAuth(client, account) {
                                client.sync(
                                    SyncMailParams(
                                        accountId = account,
                                        folderId = folder,
                                        limit = MAILBOX_SYNC_LIMIT,
                                        folders = withFolderList,
                                        deferTail = true,
                                    ),
                                )
                            }
                        }
                        null
                    } catch (error: AccountSyncException) {
                        error
                    }
                }
            }
        try {
            val error = sync.await()
            if (failure == null) failure = error
        } finally {
            if (sync.isCompleted && initialMailboxSyncs[key] == sync) initialMailboxSyncs.remove(key)
        }
    }
    return failure
}

private fun MeronMobileState.reportMailboxSyncFailure(
    accountId: String,
    folder: String,
    error: Throwable,
) {
    val contextual = error as? AccountSyncException
    val failedAccountId = contextual?.accountId ?: accountId.takeUnless(::isMergedAccount)
    val message = contextual?.cause?.message ?: error.message ?: trs("mail.toast.syncFailed")
    syncError = MobileSyncError(failedAccountId, message)
    if (failedAccountId != null && message.contains("account needs reconnect")) {
        refreshAccountReconnectState(failedAccountId)
    }
    status = trsError("mail.toast.syncFailed", error)
    Log.w("MailLoad", "sync failed account=$accountId folder=$folder initialThreadsLoaded=$initialThreadsLoaded syncing=$syncing", error)
}

/** The blocking loader's watchdog fallback. A request still out owns the
 *  loading flags and its token: its core call isn't cancelled, so clearing
 *  `syncing` here would let a retry replace the token and throw away the late
 *  but valid result. Only a loader with no request behind it is unblocked. */
internal fun MeronMobileState.expireBlockingMailboxLoad() {
    if (syncing && activeMailboxLoadKey != null) {
        Log.w(
            "MailLoad",
            "mail load still pending past the UI budget activeLoad=$activeMailboxLoadKey selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
        )
        blockingMailboxLoadSlow = true
        return
    }
    Log.w(
        "MailLoad",
        "mail UI unblocked accounts=${coreAccounts.size} syncing=$syncing initialThreadsLoaded=$initialThreadsLoaded selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
    )
    syncing = false
    initialThreadsLoaded = true
    blockingMailboxLoadSlow = false
    errorBanner = trs("mobile.status.inboxLoadTimedOut")
}

private fun MeronMobileState.finishMailboxLoad() {
    activeMailboxLoadKey = null
    activeInitialMailboxKey = null
    activeMailboxLoadStartedAtMillis = 0L
    blockingMailboxLoadWarned = false
    blockingMailboxLoadSlow = false
    syncing = false
    syncingUnfetchedMailbox = false
    initialThreadsLoaded = true
    reloadPeople()
}

// A reload that stepped aside for the load that just settled was asking about
// a store that load had already read — the draft a post-send discard removed
// is still in the rows just painted, so the card keeps its Draft badge and
// counts the draft. Run the reload now that nothing is in its way.
private fun MeronMobileState.runDeferredMailboxReload(
    settledKey: MailboxCacheKey,
    accountId: String,
    folder: String,
    allowUnfetchedSync: Boolean,
) {
    val deferred = deferredMailboxReload?.takeIf { it.key == settledKey } ?: return
    deferredMailboxReload = null
    syncCoreThreads(
        accountOverride = accountId,
        folderOverride = folder,
        syncFirst = false,
        refreshSearch = deferred.refreshSearch,
        syncUnfetched = allowUnfetchedSync && deferred.syncUnfetched,
    )
}

// Second phase of a first-load sync: fetch the full header page for each mail
// account, then re-read the store so the visible list picks up the older
// threads. Best-effort — the small first page is already on screen, so a
// failure here only costs depth, not the inbox.
private fun MeronMobileState.deepenMailboxSync(
    accountId: String,
    folder: String,
    accounts: List<AccountSummary>,
) {
    val mailAccounts = accounts.filterNot { accountSummaryIsRss(it) }
    if (mailAccounts.isEmpty()) return
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                mailAccounts.forEach { account ->
                    withManagedGoogleAuth(client, account.id) {
                        val accountFolders =
                            parseFolderListResponse(client.listFolders(FolderListParams(accountId = account.id)))
                        val targetFolder =
                            unifiedAccountFolder(accountFolders, folder) ?: return@withManagedGoogleAuth "{}"
                        client.sync(
                            SyncMailParams(
                                accountId = account.id,
                                folderId = targetFolder,
                                limit = MAILBOX_SYNC_LIMIT,
                                folders = false,
                                deferTail = true,
                            ),
                        )
                    }
                }
            }
        }.onSuccess {
            Log.i("MailLoad", "deep sync done account=$accountId folder=$folder accounts=${mailAccounts.size}")
            if (mailboxSyncKey(accountId, folder) == mailboxSyncKey(selectedCoreAccountId, selectedCoreFolder)) {
                syncCoreThreads(accountOverride = accountId, folderOverride = folder, syncFirst = false)
            }
        }.onFailure {
            Log.w("MailLoad", "deep sync failed account=$accountId folder=$folder", it)
        }
    }
}

internal fun MeronMobileState.refreshAfterFeedSettings(
    threadId: String,
    accountId: String,
) {
    status = trs("feeds.settings.saved")
    refreshFeedCards(threadId, accountId)
    scope.launch {
        refreshOpenThreadFor(accountId)
        val response =
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(MobileMailCommandClient(core).syncRss(SyncRssParams(accountId = accountId)))
                }
            }.onFailure {
                if (it is CancellationException) throw it
                Log.w("MailLoad", "RSS sync after settings change failed account=$accountId", it)
            }.getOrNull() ?: return@launch
        parseSyncNewMessages(response)?.let {
            if (!inboxListShowsArrivals(accountId)) mobileHost.notifyNewMail(it)
        }
        refreshFeedCards(threadId, accountId)
        refreshOpenThreadFor(accountId)
    }
}

internal fun MeronMobileState.addFeedToSelectedRssAccount(settings: RssFeedSettings? = null) {
    if (addFeedSubmitting) return
    val account = coreAccounts.firstOrNull { it.id == selectedCoreAccountId }
    val feedUrl = addFeedUrl.trim()
    if (account == null || !accountSummaryIsRss(account)) {
        addFeedError = trs("mobile.status.selectRssAccountFirst")
        return
    }
    if (feedUrl.isBlank()) {
        addFeedError = trs("mobile.status.feedUrlRequired")
        return
    }
    if (!coreLoaded) {
        addFeedError = coreUnavailableMessage
        return
    }
    // Added from a folder's list, the feed is filed in that folder.
    val folder = selectedCoreFolder.takeUnless { it.equals(INBOX_FOLDER, ignoreCase = true) }.orEmpty()
    addFeedError = ""
    addFeedSubmitting = true
    status = trs("mobile.status.addingFeed")
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).addRssFeed(
                    AddRssFeedParams(accountId = account.id, feedUrl = feedUrl, folder = folder, settings = settings),
                )
            }
        }.onSuccess {
            addFeedSubmitting = false
            addFeedUrl = ""
            addFeedError = ""
            showAddFeedDialog = false
            status = trs("feeds.added")
            syncCoreThreads(
                accountOverride = account.id,
                syncFirst = settings?.fetchFullArticle == true,
                successStatus = trs("feeds.added"),
            )
        }.onFailure {
            addFeedSubmitting = false
            addFeedError = trsError("mobile.status.addFeedFailed", it)
        }
    }
}

// Accounts that still have a pagination cursor for the visible mailbox. Shared
// between loadMoreCoreThreads and the UI's canLoadMore flag so the load-more
// affordance never shows when a load would silently no-op (e.g. the only
// remaining cursors belong to accounts excluded from the Unified inbox).
internal fun pageableMailAccounts(
    selectedAccountId: String,
    accounts: List<AccountSummary>,
    mailboxCursor: String,
): List<AccountSummary> {
    val accountId = selectedAccountId.ifBlank { UNIFIED_ACCOUNT_ID }
    return if (accountId == UNIFIED_ACCOUNT_ID) {
        accounts.filter { it.includedInUnified && mailboxCursor.isNotBlank() }
    } else {
        accounts.filter { it.id == accountId && mailboxCursor.isNotBlank() }
    }
}

internal fun MeronMobileState.pageableCoreAccounts(): List<AccountSummary> =
    if (selectedCoreAccountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(selectedCoreFolder)) {
        coreAccounts.filter { mailboxCursor.isNotBlank() }
    } else if (isViewAccount(selectedCoreAccountId)) {
        if (mailboxCursor.isBlank()) emptyList() else viewAccounts(selectedCoreAccountId)
    } else {
        pageableMailAccounts(selectedCoreAccountId, coreAccounts, mailboxCursor)
    }

// `quiet` suppresses the "Loaded N older message(s)" status for auto-fired
// pagination — store reloads (e.g. after a background sync event) shrink the
// list back to its first page, and the resulting refetch chain would otherwise
// toast once per page.
internal fun MeronMobileState.loadMoreCoreThreads(quiet: Boolean = false) {
    if (!coreLoaded || loadingMoreThreads) return
    val accountId = selectedCoreAccountId.ifBlank { UNIFIED_ACCOUNT_ID }
    val requestedFolder = selectedCoreFolder.ifBlank { INBOX_FOLDER }
    val query = mailSearch
    val searchScope = mailSearchScope
    val filter = mailFilter
    val attachmentsOnly = mailAttachmentsOnly
    val selectedAccounts = pageableCoreAccounts()
    if (selectedAccounts.isEmpty()) return
    loadingMoreThreads = true
    val folderGeneration = mailboxFolderGeneration
    scope.launchThreadListRead(threadRemovalGuard) { read ->
        val folderReadVersion = folderReadGuard.version
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                if (accountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(requestedFolder)) {
                    loadUnifiedStarred(client = client, query = query, filter = filter, attachmentsOnly = attachmentsOnly, beforeCursor = mailboxCursor)
                } else if (accountId == UNIFIED_ACCOUNT_ID) {
                    loadUnifiedInbox(
                        client = client,
                        accounts = selectedAccounts,
                        query = query,
                        searchScope = searchScope,
                        filter = filter,
                        attachmentsOnly = attachmentsOnly,
                        syncFirst = false,
                        beforeCursor = mailboxCursor,
                        folderRole = requestedFolder,
                    )
                } else if (isViewAccount(accountId)) {
                    loadCustomView(
                        client = client,
                        viewAccount = accountId,
                        accounts = selectedAccounts,
                        query = query,
                        searchScope = searchScope,
                        filter = filter,
                        attachmentsOnly = attachmentsOnly,
                        beforeCursor = mailboxCursor,
                    )
                } else {
                    loadAccountInbox(
                        client,
                        selectedAccounts.first(),
                        requestedFolder,
                        query = query,
                        searchScope = searchScope,
                        filter = filter,
                        attachmentsOnly = attachmentsOnly,
                        syncFirst = false,
                        beforeCursor = mailboxCursor,
                    )
                }
            }
        }.onSuccess { result ->
            // A page read before a folder rename holds the old names; drop it.
            if (folderGeneration != mailboxFolderGeneration) {
                loadingMoreThreads = false
                return@onSuccess
            }
            if (result.folders.isNotEmpty()) {
                coreFolders = reconcileFolderUnread(result.folders, folderReadVersion)
                foldersByAccount = foldersByAccount + reconcileFolderUnread(result.folders, folderReadVersion).groupBy { it.accountId }
            }
            val existingIds = coreThreads.map { it.id }.toSet()
            val appended = withLocalDraftFlags(read.filter(result.threads)).filterNot { it.id in existingIds }
            coreThreads = read.filter(coreThreads + appended).sortedByDescending { it.dateEpochSeconds }
            mailboxCursor = result.nextCursor
            mailboxAccountCursors = result.accountCursors
            // One more page is on screen, so event-driven reloads have to re-read
            // this deep to keep it there.
            mailboxPageDepth = (mailboxPageDepth + MAILBOX_PAGE_SIZE).coerceAtMost(MAILBOX_MAX_RELOAD_DEPTH)
            cacheVisibleMailbox()
            loadingMoreThreads = false
            errorBanner = null
            if (result.searchIncomplete) {
                // Older server matches could not be fetched; the list ends at
                // what this device has cached.
                status = trs("threads.searchServerUnavailable")
            } else if (!quiet) {
                status = if (appended.isEmpty()) trs("mobile.status.noOlderMessages") else trs("mobile.ios.loadedOlderMessageCount", mapOf("count" to appended.size))
            }
        }.onFailure {
            loadingMoreThreads = false
            errorBanner = it.message ?: trs("mobile.status.loadMoreFailed")
            status = trsError("mobile.status.loadMoreFailed", it)
        }
    }
}

internal suspend fun MeronMobileState.loadAccountInbox(
    client: MobileMailCommandClient,
    account: AccountSummary,
    requestedFolder: String,
    query: String = mailSearch,
    searchScope: SearchScope = mailSearchScope,
    filter: FilterMode = mailFilter,
    attachmentsOnly: Boolean = mailAttachmentsOnly,
    syncFirst: Boolean = true,
    beforeCursor: String? = null,
    syncLimit: Int = MAILBOX_SYNC_LIMIT,
    listLimit: Int = MAILBOX_PAGE_SIZE,
    refreshSearch: Boolean = true,
): MailboxLoadResult {
    // When syncFirst is false we read whatever the local (encrypted) store
    // already has — used on startup so the inbox shows instantly without a
    // server round-trip. Pull-to-sync / "Sync now" still fetch from server.
    Log.i(
        "MailLoad",
        "loadAccountInbox start account=${account.id} requestedFolder=$requestedFolder syncFirst=$syncFirst beforeCursor=${beforeCursor?.isNotBlank() == true} query=${query.isNotBlank()} filter=${filter.protocolValue()}",
    )
    if (syncFirst) {
        Log.i("MailLoad", "loadAccountInbox sync account=${account.id} folder=$requestedFolder rss=${accountSummaryIsRss(account)}")
        syncAccountFromServer(client, account, requestedFolder, syncLimit)
    }
    val foldersJson = client.listFolders(FolderListParams(accountId = account.id))
    val folders = parseFolderListResponse(foldersJson)
    // Prefer an exact match for case-sensitive names. Older selections may
    // have different casing, including the default "inbox".
    val folder =
        folders.firstOrNull { it.name == requestedFolder }?.name
            ?: folders.firstOrNull { it.name.equals(requestedFolder, ignoreCase = true) }?.name
            ?: folders.firstOrNull { it.name.equals(INBOX_FOLDER, ignoreCase = true) }?.name
            ?: folders.firstOrNull()?.name
            ?: requestedFolder
    Log.i("MailLoad", "loadAccountInbox folders account=${account.id} count=${folders.size} resolvedFolder=$folder")
    if (!accountSummaryIsRss(account) && query.isNotBlank() && refreshSearch) {
        // The refreshed search is a live IMAP operation even when syncFirst is
        // false. Keep token upkeep out of the cache-first request so local
        // matches can paint without waiting for the network.
        ensureManagedGoogleToken(client, account.id)
    }
    val threadsJson =
        client.listThreads(
            ThreadListParams(
                accountId = account.id,
                folderId = folder,
                query = query.trim(),
                scope = searchScope.protocolValue(),
                filter = filter.protocolValue(),
                attachments = attachmentsOnly,
                beforeCursor = beforeCursor,
                refresh = refreshSearch,
                // Paging forward always fetches a single page; only a reload of
                // the whole mailbox re-requests the depth already on screen.
                limit = if (beforeCursor == null) listLimit else MAILBOX_PAGE_SIZE,
            ),
        )
    val page = parseThreadListPage(threadsJson).let { it.copy(threads = it.threads.withAllFeedsLabel(trs("feeds.allArticles"))) }
    val foldersWithPageUnread =
        page.folderUnread?.let { unread ->
            folders.map { item ->
                if (item.name.equals(folder, ignoreCase = folder.equals(INBOX_FOLDER, ignoreCase = true))) {
                    item.copy(unread = unread)
                } else {
                    item
                }
            }
        } ?: folders
    Log.i(
        "MailLoad",
        "loadAccountInbox threads account=${account.id} folder=$folder count=${page.threads.size} cursor=${page.nextCursor.isNotBlank()}",
    )
    return MailboxLoadResult(
        folders = foldersWithPageUnread,
        folder = folder,
        threads = page.threads,
        unreadCount = page.folderUnread,
        nextCursor = page.nextCursor,
        folderSynced = page.folderSynced,
        searchIncomplete = page.searchIncomplete,
    )
}

internal suspend fun MeronMobileState.loadUnifiedInbox(
    client: MobileMailCommandClient,
    accounts: List<AccountSummary>,
    query: String = mailSearch,
    searchScope: SearchScope = mailSearchScope,
    filter: FilterMode = mailFilter,
    attachmentsOnly: Boolean = mailAttachmentsOnly,
    syncFirst: Boolean = true,
    beforeCursor: String? = null,
    syncLimit: Int = MAILBOX_SYNC_LIMIT,
    listLimit: Int = MAILBOX_PAGE_SIZE,
    refreshSearch: Boolean = true,
    /**
     * Which special-use folder the view is on. The unified view addresses
     * mailboxes by role: the core resolves each account's own Sent/Archive/…
     * and leaves out accounts whose server has none.
     */
    folderRole: String = INBOX_FOLDER,
): MailboxLoadResult {
    val role = unifiedFolderRole(folderRole)
    if (syncFirst) {
        accounts.forEach { account ->
            withSyncAccountContext(account.id) {
                if (accountSummaryIsRss(account)) {
                    if (role == INBOX_FOLDER) {
                        client.syncRss(SyncRssParams(accountId = account.id))
                    }
                } else {
                    withManagedGoogleAuth(client, account.id) {
                        var accountFolders =
                            parseFolderListResponse(client.listFolders(FolderListParams(accountId = account.id)))
                        var targetFolder = unifiedAccountFolder(accountFolders, role)
                        // A cold cache cannot resolve a provider-specific Sent /
                        // Archive name. Refresh folder metadata through Inbox,
                        // then resolve the role again before syncing its mailbox.
                        if (targetFolder == null) {
                            client.sync(
                                SyncMailParams(
                                    accountId = account.id,
                                    folderId = INBOX_FOLDER,
                                    limit = syncLimit,
                                    folders = true,
                                    deferTail = true,
                                ),
                            )
                            accountFolders =
                                parseFolderListResponse(client.listFolders(FolderListParams(accountId = account.id)))
                            targetFolder = unifiedAccountFolder(accountFolders, role)
                        }
                        if (targetFolder != null) {
                            client.sync(
                                SyncMailParams(
                                    accountId = account.id,
                                    folderId = targetFolder,
                                    limit = syncLimit,
                                    folders = true,
                                    deferTail = true,
                                ),
                            )
                        } else {
                            "{}"
                        }
                    }
                }
            }
        }
    }
    val folders =
        accounts.flatMap { account ->
            withSyncAccountContext(account.id) {
                parseFolderListResponse(client.listFolders(FolderListParams(accountId = account.id)))
            }
        }
    if (query.isNotBlank() && refreshSearch) {
        // Unified live search fans out inside one core call and falls back per
        // account, so refresh all managed mail tokens before issuing it.
        accounts.filterNot(::accountSummaryIsRss).forEach { account ->
            ensureManagedGoogleToken(client, account.id)
        }
    }
    val page =
        parseThreadListPage(
            client.listThreads(
                ThreadListParams(
                    accountId = UNIFIED_ACCOUNT_ID,
                    folderId = role,
                    folderRole = role,
                    query = query.trim(),
                    scope = searchScope.protocolValue(),
                    filter = filter.protocolValue(),
                    attachments = attachmentsOnly,
                    beforeCursor = beforeCursor,
                    refresh = refreshSearch,
                    // The core fans this out per account, so the limit is a
                    // per-account depth here too — matching how load-more appends
                    // one page from each account.
                    limit = if (beforeCursor == null) listLimit else MAILBOX_PAGE_SIZE,
                ),
            ),
        )
    return MailboxLoadResult(
        folders = folders,
        folder = role,
        threads = page.threads,
        // Only the inbox rolls up into the drawer's unread badge; the other
        // unified folders have no badge to keep in sync.
        unreadCount = page.folderUnread.takeIf { role == INBOX_FOLDER },
        nextCursor = page.nextCursor,
        folderSynced = page.folderSynced,
        searchIncomplete = page.searchIncomplete,
        unsyncedFolders = page.unsyncedFolders,
    )
}

/** A page of the custom view [viewAccount] addresses, whose folders the core
 *  resolves and merges itself. [accounts] are the ones it lists mail of. */
internal suspend fun MeronMobileState.loadCustomView(
    client: MobileMailCommandClient,
    viewAccount: String,
    accounts: List<AccountSummary>,
    query: String,
    searchScope: SearchScope,
    filter: FilterMode,
    attachmentsOnly: Boolean,
    beforeCursor: String? = null,
    listLimit: Int = MAILBOX_PAGE_SIZE,
    refreshSearch: Boolean = true,
): MailboxLoadResult {
    val folders =
        accounts.flatMap { account ->
            withSyncAccountContext(account.id) {
                parseFolderListResponse(client.listFolders(FolderListParams(accountId = account.id)))
            }
        }
    if ((query.isNotBlank() || customViewFor(viewAccount)?.isSavedSearch == true) && refreshSearch) {
        accounts.forEach { ensureManagedGoogleToken(client, it.id) }
    }
    val page =
        parseThreadListPage(
            requireCoreOk(
                client.listThreads(
                    ThreadListParams(
                        accountId = viewAccount,
                        folderId = INBOX_FOLDER,
                        query = query.trim(),
                        scope = searchScope.protocolValue(),
                        filter = filter.protocolValue(),
                        attachments = attachmentsOnly,
                        beforeCursor = beforeCursor,
                        refresh = refreshSearch,
                        limit = if (beforeCursor == null) listLimit else MAILBOX_PAGE_SIZE,
                    ),
                ),
            ),
        )
    return MailboxLoadResult(
        folders = folders,
        folder = INBOX_FOLDER,
        threads = page.threads,
        nextCursor = page.nextCursor,
        searchIncomplete = page.searchIncomplete,
        unsyncedFolders = page.unsyncedFolders,
    )
}

/**
 * The unified starred listing. Unlike the other unified folders this is not a
 * mailbox any account owns: the core returns the starred *items* themselves —
 * single messages and feed entries across every account — which the list shows
 * as rows the same way a thread is shown.
 */
internal suspend fun MeronMobileState.loadUnifiedStarred(
    client: MobileMailCommandClient,
    query: String = mailSearch,
    filter: FilterMode = mailFilter,
    attachmentsOnly: Boolean = mailAttachmentsOnly,
    beforeCursor: String? = null,
    limit: Int = MAILBOX_PAGE_SIZE,
): MailboxLoadResult {
    val page =
        parseStarredItemsPage(
            client.listStarredItems(
                StarredItemsParams(
                    query = query.trim(),
                    filter = filter.protocolValue(),
                    attachments = attachmentsOnly,
                    limit = limit,
                    beforeCursor = beforeCursor,
                ),
            ),
        )
    val rows = page.items.map { it.toThreadSummary() }
    return MailboxLoadResult(
        folders = emptyList(),
        folder = STARRED_FOLDER,
        threads = rows,
        nextCursor = page.nextCursor,
    )
}

internal suspend fun MeronMobileState.loadAccountFolders(
    client: MobileMailCommandClient,
    account: AccountSummary,
): List<FolderSummary> {
    val foldersJson = client.listFolders(FolderListParams(accountId = account.id))
    return parseFolderListResponse(foldersJson)
}
