package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.DriveFileRenameOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.FolderDelete
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.NotificationsNone
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.accountSummaryIsRss

/** Search, and the open folder's ⋯ menu. */
@Composable
internal fun MeronMobileState.MailboxActions(
    selectedAccount: AccountSummary?,
    selectedAccountIsRss: Boolean,
    onOpenSearch: () -> Unit,
    importOpml: (PickedFile?) -> Unit,
) {
    IconButton(onClick = onOpenSearch) {
        Icon(
            Icons.Filled.Search,
            contentDescription = searchLabel(selectedAccountIsRss),
        )
    }
    Box {
        IconButton(onClick = { mailboxMenuOpen = true }) {
            Icon(
                Icons.Filled.MoreVert,
                contentDescription =
                    if (selectedAccountIsRss) {
                        tr("feeds.manageSubscription")
                    } else {
                        tr("threads.actions.title")
                    },
            )
        }
        MeronDropdownMenu(
            expanded = mailboxMenuOpen,
            onDismissRequest = { mailboxMenuOpen = false },
            modifier = Modifier.width(260.dp),
        ) {
            MailboxMenuItems(selectedAccount, selectedAccountIsRss, importOpml)
        }
    }
}

/** The open folder's ⋯ menu: filters, then the folder, then the account. */
@Composable
private fun MeronMobileState.MailboxMenuItems(
    selectedAccount: AccountSummary?,
    selectedAccountIsRss: Boolean,
    importOpml: (PickedFile?) -> Unit,
) {
    val loadedUnread = coreThreads.any { it.unread }
    val customView = customViewFor(selectedCoreAccountId)
    val folderUnreadTotal =
        if (selectedCoreAccountId == UNIFIED_ACCOUNT_ID) {
            val includedAccountIds =
                coreAccounts.filter { it.includedInUnified }.map { it.id }.toSet()
            coreFolders
                .filter { it.accountId in includedAccountIds }
                .groupBy { it.accountId }
                .values
                .sumOf { accountFolders -> folderUnread(accountFolders, INBOX_FOLDER) }
        } else if (customView != null) {
            viewUnread(customView, coreFolders)
        } else {
            folderUnread(
                coreFolders.filter { it.accountId == selectedCoreAccountId },
                selectedCoreFolder,
            )
        }
    val listsPeople = customView?.listsPeople == true
    // The folders of a list of people have newsletters too, which it leaves out.
    val showMarkAllRead = if (listsPeople) (people.unread[selectedCoreAccountId] ?: 0) > 0 else folderUnreadTotal > 0 || loadedUnread
    val showAccountActions = selectedAccount != null
    // Emptying is offered only in a per-account Trash or Junk
    // folder — never the unified inbox, which spans accounts.
    val emptiableFolder =
        if (selectedAccountIsRss || isMergedAccount(selectedCoreAccountId)) {
            null
        } else {
            coreFolders.firstOrNull { folder ->
                folder.accountId == selectedCoreAccountId &&
                    folder.name == selectedCoreFolder &&
                    (folder.role == "trash" || folder.role == "junk")
            }
        }
    // Deleting the folder itself is offered only for an
    // ordinary folder (a feed folder too, whose feeds
    // stay); anything nested under it goes too.
    val deletableMailboxFolder =
        deletableFolder(coreFolders, selectedCoreAccountId, selectedCoreFolder)
    // Renaming follows the delete rule.
    val renamableMailboxFolder = deletableMailboxFolder
    val notifiableMailboxFolder =
        if (selectedAccountIsRss) {
            null
        } else {
            notifiableFolder(coreFolders, selectedCoreAccountId, selectedCoreFolder)
        }
    // Any single mail or feed account can gain a folder;
    // the unified inbox cannot.
    val newFolderAccount =
        selectedAccount?.takeIf { selectedCoreAccountId != UNIFIED_ACCOUNT_ID }
    val showFolderActions = newFolderAccount != null || renamableMailboxFolder != null
    FilterModeSegmentedControl(
        filter = if (listsPeople) peopleFilter(mailFilter) else mailFilter,
        onFilterChange = { mode ->
            mailFilter = mode
            syncCoreThreads(syncFirst = false)
        },
        modifier =
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 8.dp),
        modes = if (listsPeople) listOf(FilterMode.All, FilterMode.Unread) else FilterMode.entries,
    )
    if (!listsPeople) {
        AttachmentsOnlyMenuItem(
            checked = mailAttachmentsOnly,
            onCheckedChange = { on ->
                mailAttachmentsOnly = on
                syncCoreThreads(syncFirst = false)
            },
        )
    }
    if (showMarkAllRead || showAccountActions || customView != null) {
        HorizontalDivider(Modifier.padding(vertical = 4.dp))
    }
    if (showMarkAllRead) {
        DropdownMenuItem(
            text = { Text(tr("threads.actions.markAllAsRead")) },
            leadingIcon = {
                Icon(Icons.Filled.MarkEmailUnread, contentDescription = null)
            },
            onClick = {
                mailboxMenuOpen = false
                if (listsPeople) markPeopleRead() else markVisibleMailboxAllRead()
            },
        )
    }
    customView?.let { CustomViewMenuItems(it) }
    emptiableFolder?.let { folder ->
        DropdownMenuItem(
            text = {
                Text(
                    if (folder.role == "junk") {
                        tr("threads.actions.emptyJunk")
                    } else {
                        tr("threads.actions.emptyTrash")
                    },
                    color = MaterialTheme.colorScheme.error,
                )
            },
            leadingIcon = {
                Icon(
                    Icons.Filled.DeleteForever,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.error,
                )
            },
            onClick = {
                mailboxMenuOpen = false
                pendingEmptyFolder =
                    EmptyFolderTarget(
                        accountId = folder.accountId,
                        folderId = folder.name,
                        folderName = folder.displayName,
                        role = folder.role,
                    )
            },
        )
    }
    notifiableMailboxFolder?.let { folder ->
        DropdownMenuItem(
            text = {
                Text(
                    tr(
                        if (folder.notify) {
                            "folders.notify.disable"
                        } else {
                            "folders.notify.enable"
                        },
                    ),
                )
            },
            leadingIcon = {
                Icon(
                    if (folder.notify) {
                        Icons.Filled.NotificationsOff
                    } else {
                        Icons.Outlined.NotificationsNone
                    },
                    contentDescription = null,
                )
            },
            onClick = {
                mailboxMenuOpen = false
                setMailFolderNotify(
                    accountId = folder.accountId,
                    folderId = folder.name,
                    folderName = folder.displayName,
                    enabled = !folder.notify,
                )
            },
        )
    }
    // Changes to the folder itself, the one destructive item last.
    MailboxFolderChangeItems(newFolderAccount, renamableMailboxFolder, deletableMailboxFolder)
    if (showAccountActions) {
        MailboxAccountMenuItems(selectedAccount, divider = showMarkAllRead || showFolderActions, importOpml = importOpml)
    }
}

/** The ⋯ menu's items for a custom view: changing its name and folders, and deleting it. */
@Composable
private fun MeronMobileState.CustomViewMenuItems(view: CustomView) {
    DropdownMenuItem(
        text = { Text(tr("views.edit")) },
        leadingIcon = { Icon(Icons.Filled.Edit, contentDescription = null) },
        onClick = {
            mailboxMenuOpen = false
            openCustomViewEditor(view)
        },
    )
    DropdownMenuItem(
        text = { Text(tr("views.delete"), color = MaterialTheme.colorScheme.error) },
        leadingIcon = { Icon(Icons.Filled.Delete, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
        onClick = {
            mailboxMenuOpen = false
            pendingDeleteView = view
        },
    )
}

/** The ⋯ menu's items that change the folder: a new one, and renaming or deleting this one. */
@Composable
private fun MeronMobileState.MailboxFolderChangeItems(
    newFolderAccount: AccountSummary?,
    renamableMailboxFolder: FolderSummary?,
    deletableMailboxFolder: FolderSummary?,
) {
    if (newFolderAccount != null || renamableMailboxFolder != null) {
        HorizontalDivider(Modifier.padding(vertical = 4.dp))
    }
    newFolderAccount?.let { account ->
        DropdownMenuItem(
            text = { Text(tr("folders.newFolderOrLabel")) },
            leadingIcon = {
                Icon(Icons.Filled.CreateNewFolder, contentDescription = null)
            },
            onClick = {
                mailboxMenuOpen = false
                promptNewFolder(
                    account,
                    NewFolderPlacement.OpenMailbox(selectedCoreFolder),
                )
            },
        )
    }
    renamableMailboxFolder?.let { folder ->
        DropdownMenuItem(
            text = { Text(tr("folders.rename.action")) },
            leadingIcon = {
                Icon(Icons.Filled.DriveFileRenameOutline, contentDescription = null)
            },
            onClick = {
                mailboxMenuOpen = false
                promptRenameFolder(folder)
            },
        )
    }
    deletableMailboxFolder?.let { folder ->
        DropdownMenuItem(
            text = {
                Text(
                    tr("folders.delete.action"),
                    color = MaterialTheme.colorScheme.error,
                )
            },
            leadingIcon = {
                Icon(
                    Icons.Filled.FolderDelete,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.error,
                )
            },
            onClick = {
                mailboxMenuOpen = false
                pendingDeleteFolder =
                    DeleteFolderTarget(
                        accountId = folder.accountId,
                        folderId = folder.name,
                        folderName = folder.displayName,
                        nested =
                            nestedFolders(
                                coreFolders,
                                folder.accountId,
                                folder.name,
                            ).size,
                    )
            },
        )
    }
}

/** The ⋯ menu's account items: its settings, and a feed account's feeds. */
@Composable
private fun MeronMobileState.MailboxAccountMenuItems(
    selectedAccount: AccountSummary,
    divider: Boolean,
    importOpml: (PickedFile?) -> Unit,
) {
    if (divider) {
        HorizontalDivider(Modifier.padding(vertical = 4.dp))
    }
    DropdownMenuItem(
        text = { Text(tr("settings.account.accountSettings")) },
        leadingIcon = {
            Icon(Icons.Filled.Settings, contentDescription = null)
        },
        onClick = {
            mailboxMenuOpen = false
            accountSettingsTargetId = selectedAccount.id
            previousTopScreen = Screen.Mail
            screen = Screen.Settings
        },
    )
    if (selectedAccount.let(::accountSummaryIsRss)) {
        HorizontalDivider(Modifier.padding(vertical = 4.dp))
        DropdownMenuItem(
            text = { Text(tr("feeds.actions.addFeed")) },
            onClick = {
                mailboxMenuOpen = false
                addFeedUrl = ""
                addFeedError = ""
                showAddFeedDialog = true
            },
        )
        DropdownMenuItem(
            text = { Text(tr("common.import")) },
            onClick = {
                mailboxMenuOpen = false
                services.pickFile(
                    listOf("text/xml", "application/xml", "text/*", "*/*"),
                    importOpml,
                )
            },
        )
        DropdownMenuItem(
            text = { Text(tr("common.export")) },
            onClick = {
                mailboxMenuOpen = false
                exportOpmlForSelectedAccount()
            },
        )
    }
}
