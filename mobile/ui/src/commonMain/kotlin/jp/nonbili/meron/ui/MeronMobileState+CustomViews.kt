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
            .filter { old -> views.none { it.id == old.id && it.folders == old.folders && it.query == old.query && it.groupBy == old.groupBy } }
            .map { viewAccountId(it.id) }
    val removed = changed.filter { account -> views.none { viewAccountId(it.id) == account } }
    val personView = people.open?.let { customViewFor(it.viewAccount) }
    customViews = views
    customViewsLoaded = true
    mailboxCache = mailboxCache.filterKeys { it.accountId !in changed }
    // A page still being read for the old folders must not join the new list.
    if (changed.isNotEmpty()) mailboxFolderGeneration += 1
    customViewEditor?.let { editor ->
        if (!editor.isNew && views.none { it.id == editor.view.id }) customViewEditor = null
    }
    removed.forEach { clearMailFolderForAccount(prefs, it) }
    people.forgetList(changed)
    closeUnlistedPerson(personView)
    // Before the accounts are in, applyAccounts settles the selection.
    if (coreAccounts.isEmpty()) return
    if (!mailSelectionExists(selectedCoreAccountId)) {
        leaveCustomView()
    } else if (selectedCoreAccountId in changed) {
        // Rows picked from a folder no longer listed, or that a saved search no
        // longer matches, must not be acted on unseen.
        selectedMailThreadIds = emptySet()
        mailSelectionMenuOpen = false
        // The rows stay up until the new list is read, but it starts over: the
        // old cursor names the old folders.
        mailboxCursor = ""
        visibleMailboxKey = null
        syncCoreThreads(syncFirst = false, syncUnfetched = true)
    } else {
        // The list may have been opened before its view was known.
        loadPeople(onlyNew = true)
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

/** Open the editor for [view], or for a new one filled in with [initial] (its
 *  id aside), on fresh views and folder lists. */
@OptIn(ExperimentalUuidApi::class)
internal fun MeronMobileState.openCustomViewEditor(
    view: CustomView? = null,
    initial: CustomView? = null,
) {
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
                view =
                    customViews.firstOrNull { it.id == view?.id }
                        ?: (initial ?: CustomView(id = "", name = "")).copy(id = Uuid.random().toString()),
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

/** [folder] as [accountId] lists it: the inbox answers to "INBOX" whatever its name. */
private fun MeronMobileState.wireFolderName(
    accountId: String,
    folder: String,
): String {
    if (!folder.equals(INBOX_FOLDER, ignoreCase = true)) return folder
    val folders = foldersByAccount[accountId] ?: coreFolders.filter { it.accountId == accountId }
    return folders.firstOrNull { it.role == "inbox" }?.name ?: folder
}

/**
 * The folders an account-wide search of [folder] in [accountId] reads, as the
 * core's `query_folders` picks them: on an account with All Mail, a text
 * search reads the folder, Inbox, Sent and All Mail; any other, and a tag
 * search, every folder but Trash, Junk and those that hold no mail of their
 * own. The saved search lists a message in several of them once.
 */
private fun MeronMobileState.accountSearchFolders(
    accountId: String,
    folder: String,
    tagged: Boolean,
): List<CustomViewFolder> {
    val folders = foldersByAccount[accountId] ?: coreFolders.filter { it.accountId == accountId }
    val current = wireFolderName(accountId, folder)
    val allMail = folders.firstOrNull { it.specialUse == "all" }
    val names =
        if (allMail != null && !tagged) {
            listOf(current) + listOf("inbox", "sent").mapNotNull { role -> folders.firstOrNull { it.role == role }?.name } + allMail.name
        } else {
            listOf(current) +
                folders
                    .filterNot { it.role == "trash" || it.role == "junk" || it.specialUse == "flagged" || it.specialUse == "noselect" }
                    .map { it.name }
        }
    return names.filter { it.isNotBlank() }.distinct().map { CustomViewFolder(accountId, it) }
}

private val TAG_TERM = Regex("""(^|[\s(])-?tag:""", RegexOption.IGNORE_CASE)

/**
 * The mailboxes a search for [query] of the list on screen reads, for the
 * search saved from it to keep to. Tags, and an all-folders search, span each
 * account the list reads.
 */
internal fun MeronMobileState.listedViewFolders(query: String): List<CustomViewFolder> {
    val account = selectedCoreAccountId
    val tagged = TAG_TERM.containsMatchIn(query)
    val spans = mailSearchScope == SearchScope.All || tagged
    val searched = { listed: List<CustomViewFolder> ->
        listed
            .flatMap { folder ->
                if (spans) {
                    accountSearchFolders(folder.accountId, folder.folderId, tagged)
                } else {
                    listOf(folder.copy(folderId = wireFolderName(folder.accountId, folder.folderId)))
                }
            }.distinctBy { "${it.accountId}\n${it.folderId}" }
    }
    return when {
        isViewAccount(account) -> {
            searched(viewFoldersOf(account))
        }

        account == UNIFIED_ACCOUNT_ID -> {
            val role = unifiedFolderRole(selectedCoreFolder)
            searched(
                coreAccounts
                    .filter { it.includedInUnified && !accountSummaryIsRss(it) }
                    .mapNotNull { item ->
                        val folders = foldersByAccount[item.id] ?: coreFolders.filter { it.accountId == item.id }
                        unifiedAccountFolder(folders, role)?.let { CustomViewFolder(item.id, it) }
                    },
            )
        }

        account.isNotBlank() && selectedCoreFolder.isNotBlank() -> {
            searched(listOf(CustomViewFolder(account, selectedCoreFolder)))
        }

        else -> {
            emptyList()
        }
    }
}

/** Save the editor's view; a new one opens. The editor stays up, saying why,
 *  when it could not be saved. */
internal fun MeronMobileState.saveCustomView(view: CustomView) {
    val editor = customViewEditor ?: return
    val next = view.copy(name = view.name.trim(), query = view.query.trim())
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
                // A search on screen would narrow a new saved search, often to
                // nothing: it is the one just saved, or one the view now stands
                // in for. Nor does one it was made from say anything of people.
                if (next.isSavedSearch || next.listsPeople || editor.view.isSavedSearch) mailSearch = ""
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
