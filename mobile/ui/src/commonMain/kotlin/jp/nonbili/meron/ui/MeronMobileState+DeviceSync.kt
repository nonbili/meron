package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.parseAccountListResponse
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal suspend fun MeronMobileState.applyDeviceSync(applied: DeviceSyncApplied) =
    deviceSync.applyLock.withLock {
        deviceSync.takeApplied(applied)
        val kinds = applied.kinds
        if ("setting" in kinds) reloadSettings()
        if ("rule" in kinds || "rule_order" in kinds) syncedRulesRevision++
        if (kinds.any { it.startsWith("pgp_") }) syncedEncryptionRevision++
        if ("carddav_account" in kinds || "carddav_book" in kinds) addressBooksVersion++
        // A calendar removed elsewhere takes its task list along, what was not
        // sent from it going to a list of this device's.
        if (kinds.any { it in setOf("task", "task_list", "dav_account", "dav_calendar") }) reloadTaskListsAndTasks()
        if ("dav_account" in kinds || "dav_calendar" in kinds) {
            loadCalendarAccounts()
            loadSyncedCalendars()
        }
        if (screen == Screen.Calendar && kinds.any { it in setOf("event", "dav_account", "dav_calendar", "task", "task_list") }) {
            loadCalendar()
        }
        if (applied.accounts.isNotEmpty() || "feed" in kinds) {
            // A feed's change shows only on the screen read again.
            reloadChangedAccounts(applied.accounts, refreshUnchanged = true)
        }
    }

/**
 * Reads the settings again after some changed elsewhere (another device,
 * through device sync or the server). A setting still waiting to be written
 * from here stays as it is (hydrateSettingsFromCore).
 */
internal suspend fun MeronMobileState.reloadSettings() {
    syncedSettingsRevision++
    loadAppSignature()
    loadRemoteImageSenders()
    loadAlertDefaults()
    loadDetectOneTimeCodes()
    loadQuietHours()
    reloadCustomViews()
    if (deviceSync.status.enabled) readOrKeep(Unit) { deviceSync.refreshChoices() }
}

/**
 * Reads the accounts again after [named] ones changed elsewhere (another
 * device, through device sync or the server): each still there has its folders
 * read again, and what a removed one showed goes, its open thread included.
 * The list is read here, not through listAccounts(), whose job ends without a
 * list when another read supersedes it or the read fails: what was removed or
 * added is told from the list read here, and applied. Failed, nothing changes.
 * With no account changed, the screen is read again only if
 * [refreshUnchanged].
 */
internal suspend fun MeronMobileState.reloadChangedAccounts(
    named: Set<String>,
    refreshUnchanged: Boolean = false,
) {
    val (previous, listed) = readAccountsLast() ?: return
    val shown = previous.associate { it.id to it.needsReconnect }
    val accounts = parseAccountListResponse(listed)
    // Those added, removed or reconnected since the list was last read count
    // as changed too, named or not: a reload after events were missed names
    // none.
    val before = shown.keys
    val now = accounts.map { it.id }.toSet()
    val reconnected = accounts.filter { it.id in shown && shown[it.id] != it.needsReconnect }.map { it.id }
    val changed = named + (before - now) + (now - before) + reconnected
    if (changed.isEmpty() && !refreshUnchanged) return
    val affected = accounts.filter { it.id in changed }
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
        Screen.Person -> people.loadMessages()
        else -> Unit
    }
}

/**
 * Reads the account list and applies it, as the last read started: one
 * started meanwhile has this one read again, rather than act on a list older
 * than the one shown. Null when the read fails, or keeps being superseded.
 * Only a list read supersedes the reads still out (startup's, say), as it is
 * applied: a failed read leaves them to land. Returned with the accounts shown
 * just before it was applied, which such a read may have changed meanwhile.
 */
private suspend fun MeronMobileState.readAccountsLast(): Pair<List<AccountSummary>, String>? {
    repeat(ACCOUNT_READ_ATTEMPTS) {
        // First, as the selection applyAccounts settles can be a view.
        reloadCustomViews()
        val generation = accountLoadGeneration
        val listed =
            runCatching { withContext(ioDispatcher) { MobileMailCommandClient(core).listAccounts() } }
                .getOrElse {
                    if (it is CancellationException) throw it
                    // None out to land instead: this one says so.
                    if (generation == accountLoadGeneration && !accountsLoading) {
                        initialAccountsLoaded = true
                        status = trsError("mobile.status.accountListFailed", it)
                    }
                    return null
                }
        if (generation == accountLoadGeneration) {
            // An older read still out lands on nothing.
            ++accountLoadGeneration
            val shown = coreAccounts
            applyAccounts(listed)
            mobileHost.syncLiveMailPush(liveMailPushEnabled)
            return shown to listed
        }
    }
    return null
}

private const val ACCOUNT_READ_ATTEMPTS = 3
