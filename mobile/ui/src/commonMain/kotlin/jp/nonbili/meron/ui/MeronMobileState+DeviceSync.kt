package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MobileMailCommandClient
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal suspend fun MeronMobileState.applyDeviceSync(applied: DeviceSyncApplied) =
    deviceSync.applyLock.withLock {
        deviceSync.takeApplied(applied)
        val kinds = applied.kinds
        if ("setting" in kinds || applied.proxy) loadAppProxy()
        if ("setting" in kinds) {
            syncedSettingsRevision++
            loadAppSignature()
            loadRemoteImageSenders()
            loadAlertDefaults()
            loadDetectOneTimeCodes()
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
        if (applied.accounts.isNotEmpty() || "feed" in kinds) {
            listAccounts()?.join()
            val affected = coreAccounts.filter { it.id in applied.accounts }
            val folderVersion = folderReadGuard.version
            val folders =
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    affected.associate { account ->
                        account.id to readOrKeep(emptyList()) { loadAccountFolders(client, account) }
                    }
                }
            foldersByAccount = (foldersByAccount - applied.accounts) +
                folders.mapValues { (_, items) -> reconcileFolderUnread(items, folderVersion) }
            val removed = applied.accounts - affected.map { it.id }.toSet()
            if (removed.isNotEmpty()) {
                coreThreads = coreThreads.filterNot { it.accountId in removed }
                coreFolders = coreFolders.filterNot { it.accountId in removed }
                mailboxCache = mailboxCache.filterKeys { it.accountId != UNIFIED_ACCOUNT_ID && it.accountId !in removed }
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
    }
