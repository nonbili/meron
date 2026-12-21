package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.parseAccountListResponse
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal suspend fun MeronMobileState.applyDeviceSync(applied: DeviceSyncApplied) =
    deviceSync.applyLock.withLock {
        deviceSync.takeApplied(applied)
        val kinds = applied.kinds
        if ("setting" in kinds) {
            syncedSettingsRevision++
            loadAppSignature()
            loadRemoteImageSenders()
            loadAlertDefaults()
            loadDetectOneTimeCodes()
            reloadCustomViews()
            if (deviceSync.status.enabled) readOrKeep(Unit) { deviceSync.refreshChoices() }
        }
        if ("rule" in kinds || "rule_order" in kinds) syncedRulesRevision++
        if (kinds.any { it.startsWith("pgp_") }) syncedEncryptionRevision++
        if ("carddav_account" in kinds || "carddav_book" in kinds) addressBooksVersion++
        if ("task" in kinds || "task_list" in kinds) reloadTaskListsAndTasks()
        if ("dav_account" in kinds || "dav_calendar" in kinds) {
            loadCalendarAccounts()
            loadSyncedCalendars()
        }
        if (screen == Screen.Calendar && kinds.any { it in setOf("event", "dav_account", "dav_calendar", "task", "task_list") }) {
            loadCalendar()
        }
        if (applied.accounts.isNotEmpty() || "feed" in kinds) reloadChangedAccounts(applied.accounts)
    }

/**
 * Reads the accounts again after [changed] ones changed elsewhere (another
 * device, through device sync or the server): each still there has its folders
 * read again, and what a removed one showed goes, its open thread included.
 * The list is read here, not through listAccounts(), whose job ends without a
 * list when another read supersedes it or the read fails: what was removed or
 * added is told from the list read here, and applied. Failed, nothing changes.
 */
internal suspend fun MeronMobileState.reloadChangedAccounts(changed: Set<String>) {
    val listed = readAccountsLast() ?: return
    val affected = parseAccountListResponse(listed).filter { it.id in changed }
    val folderVersion = folderReadGuard.version
    val folders =
        withContext(ioDispatcher) {
            val client = MobileMailCommandClient(core)
            affected.associate { account ->
                account.id to readOrKeep(emptyList()) { loadAccountFolders(client, account) }
            }
        }
    foldersByAccount = (foldersByAccount - changed) +
        folders.mapValues { (_, items) -> reconcileFolderUnread(items, folderVersion) }
    val removed = changed - affected.map { it.id }.toSet()
    if (removed.isNotEmpty()) {
        coreThreads = coreThreads.filterNot { it.accountId in removed }
        coreFolders = coreFolders.filterNot { it.accountId in removed }
        mailboxCache = mailboxCache.filterKeys { !isMergedAccount(it.accountId) && it.accountId !in removed }
        if (selectedCoreThread?.accountId in removed) {
            selectedCoreThread = null
            messages = emptyList()
        }
    }
    when (screen) {
        Screen.Mail -> syncCoreThreads(syncFirst = false)
        Screen.Kanban -> loadKanbanBoard(refresh = false)
        else -> Unit
    }
}

/**
 * Reads the account list and applies it, as the last read started: one
 * started meanwhile has this one read again, rather than act on a list older
 * than the one shown. Null when the read fails, or keeps being superseded.
 */
private suspend fun MeronMobileState.readAccountsLast(): String? {
    repeat(ACCOUNT_READ_ATTEMPTS) {
        // First, as the selection applyAccounts settles can be a view.
        reloadCustomViews()
        // An older read still out lands on nothing.
        val generation = ++accountLoadGeneration
        val listed =
            runCatching { withContext(ioDispatcher) { MobileMailCommandClient(core).listAccounts() } }
                .getOrElse {
                    if (it is CancellationException) throw it
                    if (generation == accountLoadGeneration) {
                        accountsLoading = false
                        initialAccountsLoaded = true
                        status = trsError("mobile.status.accountListFailed", it)
                    }
                    return null
                }
        if (generation == accountLoadGeneration) {
            applyAccounts(listed)
            mobileHost.syncLiveMailPush(liveMailPushEnabled)
            return listed
        }
    }
    return null
}

private const val ACCOUNT_READ_ATTEMPTS = 3
