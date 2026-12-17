package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AppPrefsGetParams
import jp.nonbili.meron.shared.AppPrefsSetParams
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.requireCoreOk
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlin.uuid.ExperimentalUuidApi
import kotlin.uuid.Uuid

// Custom views: the user's own merged lists of folders.

internal fun MeronMobileState.customViewFor(accountId: String): CustomView? = viewIdOf(accountId).let { id -> customViews.firstOrNull { it.id == id } }

/** The mailboxes the view [accountId] addresses lists; none when it is not a view. */
internal fun MeronMobileState.viewFoldersOf(accountId: String): List<CustomViewFolder> = shownViewFolders(customViewFor(accountId), coreAccounts, foldersByAccount)

/** Whether a list can stay on [accountId]: an account, the unified inbox or a
 *  view. One whose views are still to be read is taken at its word. */
internal fun MeronMobileState.mailSelectionExists(accountId: String): Boolean =
    accountId == UNIFIED_ACCOUNT_ID ||
        coreAccounts.any { it.id == accountId } ||
        (isViewAccount(accountId) && (!customViewsLoaded || customViewFor(accountId) != null))

private suspend fun MeronMobileState.readCustomViews(): List<CustomView> =
    withContext(ioDispatcher) {
        parseCustomViews(
            requireCoreOk(MobileMailCommandClient(core).getPrefs(AppPrefsGetParams(listOf(CUSTOM_VIEWS_SETTING_KEY)))),
        )
    }

/**
 * Read the views from the core store: at startup, and after anything the core
 * edits them for (a folder rename or deletion, an account removal, a device
 * sync). Keeps the views on hand when they can't be read.
 */
internal suspend fun MeronMobileState.reloadCustomViews() {
    if (!coreLoaded) return
    val generation = ++customViewsGeneration
    val views =
        try {
            readCustomViews()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Throwable) {
            Log.w("CustomViews", "read failed", failure)
            return
        }
    // An edit or a later read knows the row better.
    if (generation == customViewsGeneration) showCustomViews(views)
}

/** Take [views] as the current ones, and bring the list on screen in line. */
private fun MeronMobileState.showCustomViews(views: List<CustomView>) {
    val changed =
        customViews
            .filter { old -> views.none { it.id == old.id && it.folders == old.folders } }
            .map { viewAccountId(it.id) }
    val removed = changed.filter { account -> views.none { viewAccountId(it.id) == account } }
    customViews = views
    customViewsLoaded = true
    mailboxCache = mailboxCache.filterKeys { it.accountId !in changed }
    // A page still being read for the old folders must not join the new list.
    if (changed.isNotEmpty()) mailboxFolderGeneration += 1
    customViewEditor?.let { editor ->
        if (!editor.isNew && views.none { it.id == editor.view.id }) customViewEditor = null
    }
    removed.forEach { clearMailFolderForAccount(prefs, it) }
    // Before the accounts are in, applyAccounts settles the selection.
    if (coreAccounts.isEmpty()) return
    if (!mailSelectionExists(selectedCoreAccountId)) {
        leaveCustomView()
    } else if (selectedCoreAccountId in changed) {
        // The rows stay up until the new list is read, but it starts over: the
        // old cursor names the old folders.
        mailboxCursor = ""
        visibleMailboxKey = null
        syncCoreThreads(syncFirst = false, syncUnfetched = true)
    }
}

/** The view on screen is gone: show the unified inbox in its place. A
 *  conversation opened from it stays open. */
private fun MeronMobileState.leaveCustomView() {
    val thread = selectedCoreThread
    val shown = messages
    val cursor = messageCursor
    selectCoreMailbox(UNIFIED_ACCOUNT_ID)
    selectedCoreThread = thread
    messages = shown
    messageCursor = cursor
    syncCoreThreads(syncFirst = false, syncUnfetched = true)
}

/**
 * Change the stored views with [edit], which is given what the store holds
 * rather than what is on screen: the row is one list, so a stale copy written
 * back would undo what the core or another device did to it. Throws, with
 * nothing changed, when the views can't be read or saved.
 */
private suspend fun MeronMobileState.editCustomViews(edit: (List<CustomView>) -> List<CustomView>) {
    customViewsWrites.withLock {
        val updated = edit(readCustomViews())
        withContext(ioDispatcher) {
            requireCoreOk(
                MobileMailCommandClient(core).setPref(AppPrefsSetParams(CUSTOM_VIEWS_SETTING_KEY, encodeCustomViews(updated))),
            )
        }
        ++customViewsGeneration
        showCustomViews(updated)
    }
}

/** Open the editor for [view], or for a new one, on fresh views and folder lists. */
@OptIn(ExperimentalUuidApi::class)
internal fun MeronMobileState.openCustomViewEditor(view: CustomView? = null) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    scope.launch {
        reloadCustomViews()
        if (view != null && customViews.none { it.id == view.id }) return@launch
        customViewError = ""
        customViewEditor =
            CustomViewEditor(
                view = customViews.firstOrNull { it.id == view?.id } ?: CustomView(id = Uuid.random().toString(), name = ""),
                isNew = view == null,
            )
        coreAccounts.filterNot(::accountSummaryIsRss).forEach { account ->
            launch {
                refreshFolderCountsFor(account.id)
                ensureAccountFolders(account.id)
            }
        }
    }
}

/** Save the editor's view; a new one opens. The editor stays up, saying why,
 *  when it could not be saved. */
internal fun MeronMobileState.saveCustomView(view: CustomView) {
    val editor = customViewEditor ?: return
    val next = view.copy(name = view.name.trim())
    if (customViewSaving || next.name.isEmpty() || next.folders.isEmpty()) return
    customViewSaving = true
    customViewError = ""
    scope.launch {
        try {
            editCustomViews { views ->
                // One deleted elsewhere meanwhile stays deleted.
                if (editor.isNew) {
                    views.filterNot { it.id == next.id } + next
                } else {
                    views.map { if (it.id == next.id) mergeCustomViewEdit(it, editor.view, next) else it }
                }
            }
            customViewEditor = null
            if (editor.isNew) {
                screen = Screen.Mail
                openCoreMailbox(viewAccountId(next.id))
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Throwable) {
            Log.w("CustomViews", "save failed", failure)
            customViewError = failure.message.orEmpty()
        } finally {
            customViewSaving = false
        }
    }
}

internal fun MeronMobileState.deleteCustomView(view: CustomView) {
    scope.launch {
        try {
            editCustomViews { views -> views.filterNot { it.id == view.id } }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Throwable) {
            Log.w("CustomViews", "delete failed", failure)
            status = failure.message.orEmpty()
        }
    }
}
